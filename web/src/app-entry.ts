// Where the page gets its backend. Swap in the real one here, and only here.

import { BackendError, type Backend } from './backend/backend';
import type { FakeControls } from './backend/fake';

export interface BackendHandle {
  backend: Backend;
  /** Development builds only: makes the fake backend's special states happen. */
  controls?: FakeControls;
}

/**
 * THE single factory for the page's backend.
 *
 * - Development builds (`npm run dev`): the in-memory fake
 *   (`backend/fake.ts`), chosen at compile time with `import.meta.env.DEV`,
 *   so a production bundle does not contain it.
 * - Production builds: the real backend, which runs the core (WebAssembly)
 *   in a Web Worker. It does not exist yet; replace the `throw` below with
 *   `return { backend: new WorkerBackend() };` (from `./backend/worker.ts`).
 */
export async function createBackend(): Promise<BackendHandle> {
  if (import.meta.env.DEV) {
    const { createDevBackend } = await import('./dev/dev-backend');
    return createDevBackend();
  }
  throw new BackendError('unsupported', 'the web backend (core in a Web Worker) is not part of this build yet');
}

/** Development builds only: pretend the browser lacks what FerryBeam needs. */
export async function devForcesUnsupported(): Promise<boolean> {
  if (import.meta.env.DEV) {
    const { devScenario } = await import('./dev/dev-backend');
    return devScenario() === 'unsupported';
  }
  return false;
}
