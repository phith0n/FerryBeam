// The dedicated worker that runs the device: it loads the core
// (WebAssembly), prepares the browser's storage, runs the node and answers
// the page (`worker-backend.ts`). One worker runs one device; it holds the
// device's Web Lock until it ends.

import init, * as core from 'ferrybeam-core-wasm';
import wasmUrl from 'ferrybeam-core-wasm-bg?url';
import type { NodeEvent } from './backend';
import { wireError, type FromWorker, type Request } from './protocol';

interface WorkerScope {
  postMessage(message: FromWorker): void;
  addEventListener(type: 'message', listener: (event: MessageEvent<Request>) => void): void;
  addEventListener(type: 'securitypolicyviolation', listener: (event: SecurityPolicyViolationEvent) => void): void;
}
const scope = self as unknown as WorkerScope;
const post = (message: FromWorker): void => scope.postMessage(message);

// Anything the page's Content-Security-Policy refuses here is a defect of
// the policy or of the build: say so where it is seen.
scope.addEventListener('securitypolicyviolation', (event) => {
  post({ level: 'error', log: `content security policy refused ${event.violatedDirective}: ${event.blockedURI}` });
});

if (import.meta.env.MODE !== 'production' && import.meta.env.VITE_FB_TRACE === '1') {
  // Development aid: every address this worker contacts.
  const seen = new Set<string>();
  const note = (kind: string, url: string): void => {
    const where = `${kind} ${url.split('?')[0]}`;
    if (seen.has(where)) return;
    seen.add(where);
    post({ level: 'info', log: `contacts: ${where}` });
  };
  const g = self as unknown as { fetch: typeof fetch; WebSocket: typeof WebSocket };
  const realFetch = g.fetch.bind(self);
  g.fetch = (input, options) => {
    note('fetch', input instanceof Request ? input.url : String(input));
    return realFetch(input, options);
  };
  const RealSocket = g.WebSocket;
  g.WebSocket = new Proxy(RealSocket, {
    construct(target, args: ConstructorParameters<typeof WebSocket>) {
      note('websocket', String(args[0]));
      return new target(...args);
    },
  });
}

/** What the core needs here that the page cannot check for it. */
function supported(): boolean {
  return typeof FileSystemFileHandle === 'function' && 'createSyncAccessHandle' in FileSystemFileHandle.prototype;
}

let loading: Promise<void> | null = null;
function load(): Promise<void> {
  loading ??= init({ module_or_path: wasmUrl }).then(() => {
    core.log_to_console?.();
  });
  return loading;
}

let booting: Promise<void> | null = null;
function boot(profile: string): Promise<void> {
  booting ??= (async () => {
    if (!supported()) {
      throw { code: 'unsupported', message: 'this browser has no synchronous file access in workers' };
    }
    await load();
    await core.boot(profile);
  })();
  return booting;
}

async function pumpEvents(): Promise<void> {
  for (;;) {
    const event = await core.next_event();
    if (event === undefined) return;
    post({ event: JSON.parse(event) as NodeEvent });
  }
}

async function answer(request: Request): Promise<unknown> {
  switch (request.op) {
    case 'boot':
      return boot(request.profile);
    case 'start':
      await boot(request.profile);
      await core.start(JSON.stringify(request.options));
      void pumpEvents();
      return undefined;
    case 'call':
      return JSON.parse(await core.call(request.method, JSON.stringify(request.args))) as unknown;
    case 'send_files':
      return JSON.parse(await core.send_files(request.files, JSON.stringify(request.to))) as unknown;
    case 'open_file':
      return core.open_file(request.item);
    case 'shutdown':
      if (loading) await core.shutdown();
      return undefined;
    case 'reset':
      // Also for a device that could not be opened: once this worker holds
      // the device's lock, its data can be marked for removal.
      try {
        await boot(request.profile);
      } catch (error) {
        const { code } = wireError(error);
        if (code === 'data_dir_locked' || code === 'unsupported') throw error;
      }
      return core.reset();
    case 'self_test':
      await boot(request.profile);
      if (!core.fs_self_test) throw { code: 'unsupported', message: 'not in this build' };
      return core.fs_self_test();
  }
}

scope.addEventListener('message', ({ data }) => {
  answer(data).then(
    (value) => post({ id: data.id, ok: true, value }),
    (error: unknown) => post({ id: data.id, ok: false, error: wireError(error) }),
  );
});
