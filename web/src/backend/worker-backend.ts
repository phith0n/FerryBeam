// The real backend: the core runs in a dedicated worker (`worker.ts`), this
// class is its `Backend` face in the page. Every method is one message to
// the worker and one reply; the node's JSON passes through unchanged.

import {
  BackendError,
  type Backend,
  type Circle,
  type CleanupReport,
  type CleanupRule,
  type Conversation,
  type DeviceId,
  type DeviceInfo,
  type EventStream,
  type ItemId,
  type PairingRequestInfo,
  type Plan,
  type Scope,
  type SendTo,
  type Settings,
  type StartOptions,
  type StorageUsage,
  type TicketKind,
  type TimelineItem,
  type Upload,
} from './backend';
import { DEVICE_LOCK, PROFILE, coreStartOptions } from './config';
import { EventHub } from './events';
import { backendError, type FromWorker, type RequestBody } from './protocol';

interface Waiting {
  resolve(value: unknown): void;
  reject(error: BackendError): void;
}

/** Resolves once nobody holds the device's lock (the worker that ran it is gone). */
function lockReleased(): Promise<void> {
  return navigator.locks.request(DEVICE_LOCK, () => undefined);
}

export class WorkerBackend implements Backend {
  private worker: Worker | null = null;
  private readonly waiting = new Map<number, Waiting>();
  private nextId = 1;
  private readonly hub = new EventHub();
  private starting: Promise<void> | null = null;

  // ------------------------------------------------------------ worker

  private spawn(): Worker {
    const worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'ferrybeam' });
    worker.onmessage = ({ data }: MessageEvent<FromWorker>) => {
      if ('event' in data) {
        this.hub.emit(data.event);
      } else if ('log' in data) {
        console[data.level](`[ferrybeam] ${data.log}`);
      } else {
        const waiter = this.waiting.get(data.id);
        this.waiting.delete(data.id);
        if (!waiter) return;
        if (data.ok) waiter.resolve(data.value);
        else waiter.reject(backendError(data.error));
      }
    };
    // The script or the module did not load, or the worker died.
    worker.onerror = (event) => {
      event.preventDefault?.();
      if (this.worker === worker) this.end(new BackendError('io', `the device's worker failed: ${event.message || 'unknown error'}`));
    };
    this.worker = worker;
    return worker;
  }

  /** Ends the worker (which lets go of the device) and fails what still waits for it. */
  private end(reason: BackendError): void {
    this.worker?.terminate();
    this.worker = null;
    this.starting = null;
    const waiting = [...this.waiting.values()];
    this.waiting.clear();
    for (const waiter of waiting) waiter.reject(reason);
  }

  private request<T>(body: RequestBody): Promise<T> {
    const worker = this.worker ?? this.spawn();
    return new Promise<T>((resolve, reject) => {
      const id = this.nextId++;
      this.waiting.set(id, { resolve: resolve as (value: unknown) => void, reject });
      worker.postMessage({ id, ...body });
    });
  }

  /** A `Node` method by its name in the core. */
  private call<T>(method: string, ...args: unknown[]): Promise<T> {
    if (!this.worker) return Promise.reject(new BackendError('shutdown', 'the node is not running'));
    return this.request<T>({ op: 'call', method, args });
  }

  // ---------------------------------------------------------- lifecycle

  start(options: StartOptions): Promise<void> {
    this.starting ??= this.request<void>({
      op: 'start',
      profile: PROFILE,
      options: coreStartOptions(options.device_name),
    }).catch((error: unknown) => {
      // A worker that could not start the device is of no further use; ending
      // it also lets go of the lock, if it got that far.
      this.end(new BackendError('shutdown', 'the device did not start'));
      throw error;
    });
    return this.starting;
  }

  async shutdown(): Promise<void> {
    if (!this.worker) return;
    this.starting = null;
    await this.request<void>({ op: 'shutdown' });
  }

  async reset(): Promise<void> {
    // The worker stops the node and marks the device's data for removal;
    // it has the files open, so it cannot remove them itself.
    await this.request<void>({ op: 'reset', profile: PROFILE });
    this.end(new BackendError('shutdown', 'the device was reset'));
    await lockReleased();
    // A new worker removes the data before it opens anything. Should the
    // page go away before that, the next start does it.
    await this.request<void>({ op: 'boot', profile: PROFILE }).catch((error: unknown) => {
      this.end(new BackendError('shutdown', 'the device was reset'));
      throw error;
    });
  }

  /** Development builds with `--dev-tools` only: the core's file system self-test. */
  selfTest(): Promise<string> {
    return this.request<string>({ op: 'self_test', profile: PROFILE });
  }

  events(): EventStream {
    return this.hub.subscribe();
  }

  // -------------------------------------------------------------- calls

  device(): Promise<DeviceInfo> {
    return this.call('device');
  }
  relayConnected(): Promise<boolean> {
    return this.call('relay_connected');
  }
  circle(): Promise<Circle> {
    return this.call('circle');
  }
  checkPresence(): Promise<void> {
    return this.call('check_presence');
  }
  createPairingTicket(kind: TicketKind): Promise<string> {
    return this.call('create_pairing_ticket', kind);
  }
  voidPairingTickets(): Promise<void> {
    return this.call('void_pairing_tickets');
  }
  pair(ticket: string): Promise<void> {
    return this.call('pair', ticket);
  }
  pendingPairingRequests(): Promise<PairingRequestInfo[]> {
    return this.call('pending_pairing_requests');
  }
  respondPairing(requestId: number, accept: boolean): Promise<void> {
    return this.call('respond_pairing', requestId, accept);
  }
  removeMember(id: DeviceId): Promise<void> {
    return this.call('remove_member', id);
  }
  rename(name: string): Promise<void> {
    return this.call('rename', name);
  }
  leaveCircle(): Promise<void> {
    return this.call('leave_circle');
  }
  sendText(text: string, to: SendTo): Promise<ItemId> {
    return this.call('send_text', text, to);
  }
  sendFiles(files: File[], to: SendTo): Promise<ItemId[]> {
    if (!this.worker) return Promise.reject(new BackendError('shutdown', 'the node is not running'));
    return this.request({ op: 'send_files', files, to });
  }
  forwardFiles(items: ItemId[], to: SendTo): Promise<ItemId[]> {
    return this.call('forward_files', items, to);
  }
  timeline(scope: Scope, before?: ItemId | null, limit?: number): Promise<TimelineItem[]> {
    return this.call('timeline', scope, before ?? null, limit ?? null);
  }
  item(id: ItemId): Promise<TimelineItem | null> {
    return this.call('item', id);
  }
  conversations(): Promise<Conversation[]> {
    return this.call('conversations');
  }
  setPinned(scope: Scope, pinned: boolean): Promise<void> {
    return this.call('set_pinned', scope, pinned);
  }
  uploads(): Promise<Upload[]> {
    return this.call('uploads');
  }
  download(item: ItemId): Promise<void> {
    return this.call('download', item);
  }
  cancel(item: ItemId): Promise<void> {
    return this.call('cancel', item);
  }
  confirmRelay(item: ItemId, allow: boolean): Promise<void> {
    return this.call('confirm_relay', item, allow);
  }
  delete(item: ItemId): Promise<void> {
    return this.call('delete', item);
  }
  deleteEverywhere(item: ItemId): Promise<void> {
    return this.call('delete_everywhere', item);
  }
  openFile(item: ItemId): Promise<File> {
    if (!this.worker) return Promise.reject(new BackendError('shutdown', 'the node is not running'));
    return this.request({ op: 'open_file', item });
  }
  markExported(items: ItemId[]): Promise<void> {
    return this.call('mark_exported', items);
  }
  deleteStored(items: ItemId[]): Promise<CleanupReport> {
    return this.call('delete_stored', items);
  }
  cleanup(rule: CleanupRule, dryRun: boolean): Promise<CleanupReport> {
    return this.call('cleanup', rule, dryRun);
  }
  storageUsage(): Promise<StorageUsage> {
    return this.call('storage_usage');
  }
  settings(): Promise<Settings> {
    return this.call('settings');
  }
  setSettings(settings: Settings): Promise<void> {
    return this.call('set_settings', settings);
  }
  plan(): Promise<Plan | null> {
    return this.call('plan');
  }
  redeemCode(code: string): Promise<Plan> {
    return this.call('redeem_code', code);
  }
}
