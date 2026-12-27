// Mirrors backend state for the UI and turns backend events into notices.
// It talks only to `Backend`, so it works unchanged over the fake and the
// real (Web Worker) backend. The same job as the app's `AppController`.

import {
  BackendError,
  type Backend,
  type Circle,
  type CleanupReport,
  type CleanupRule,
  type ConnState,
  type Conversation,
  type DeviceId,
  type DeviceInfo,
  type ErrorCode,
  type EventStream,
  type FileItem,
  type ItemId,
  type Member,
  type NodeEvent,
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
} from '../backend/backend';
import {
  ALL_DEVICES,
  EVERYTHING,
  authorOf,
  compareItemIds,
  isFile,
  isSlow,
  otherRecipients,
  sameScope,
  scopeDevice,
  scopeIncludes,
  scopeKey,
  withDevice,
} from '../backend/model';
import { WEB_MAX_FILE_BYTES, withoutBidiControls } from '../format';

/** Something the shell tells the user about, once. */
export type Notice =
  | { kind: 'incoming'; items: TimelineItem[]; scope: Scope }
  | { kind: 'downloaded'; item: FileItem }
  | { kind: 'paired'; name: string }
  | { kind: 'error'; code: ErrorCode; message: string };

/** `send_preparing` as last reported, by send id. */
export interface Preparing {
  filesDone: number;
  filesTotal: number;
  bytesDone: number;
  bytesTotal: number;
}

export type Phase = 'starting' | 'ready' | 'failed';

const PAGE = 60;

/** How often `relayConnected()` is asked. */
export const SERVICE_CHECK_MS = 2_000;
/** How long the service must stay out of reach before the page says so. */
export const SERVICE_DOWN_AFTER_MS = 10_000;

export interface StoreOptions {
  serviceCheckMs?: number;
  serviceDownAfterMs?: number;
}

/** A transfer rate from progress events (exponential moving average). */
interface RateSample {
  bytes: number;
  at: number;
  perSecond: number;
}

export class AppStore {
  phase: Phase = 'starting';
  startError: BackendError | null = null;

  self: DeviceInfo | null = null;
  circle: Circle | null = null;

  /** The conversation list, in the core's order. Every list of whom to talk with or send to shows it in this order. */
  conversations: Conversation[] = [];

  /** The conversation chosen when the main screen is a list; null while the list shows (phones). */
  openScope: Scope | null = null;
  /** The messages of `shownScope`, oldest first. */
  openItems: TimelineItem[] = [];
  openHasOlder = false;
  loadingOlder = false;

  /** Messages that arrived in a conversation while it was not open, by scope key. */
  unread = new Map<string, number>();
  pairingRequests: PairingRequestInfo[] = [];
  /** Files this device is serving, by upload id. */
  uploads = new Map<number, Upload>();
  preparing = new Map<number, Preparing>();
  /** Another device removed this one; shown until dismissed. */
  removedAlert = false;
  /** The pairing started with `pair`, while it runs. */
  pairing: Promise<void> | null = null;
  /**
   * FerryBeam's servers have been out of reach for `SERVICE_DOWN_AFTER_MS`
   * without a break. A browser reaches the other devices only through them,
   * so the page says so until they answer again.
   */
  serviceDown = false;
  /** The core's settings, once Settings has read them. */
  settings: Settings | null = null;
  /** What the kept files take, as last read; null before the first read or after a failed one. */
  storage: StorageUsage | null = null;
  storageUnknown = false;
  /** What the backend last said about the plan. */
  private lastPlan: Plan | null = null;
  private serviceTimer: ReturnType<typeof setInterval> | null = null;
  private serviceDownSince: number | null = null;
  private serviceChecking = false;
  private readonly serviceCheckMs: number;
  private readonly serviceDownAfterMs: number;

  /** Bytes per second of running downloads, by item. */
  private rates = new Map<ItemId, RateSample>();
  /** The last rate seen on a slow link: estimates for a file not started yet. */
  lastSlowRate = 0;

  private listeners = new Set<() => void>();
  private noticeListeners = new Set<(n: Notice) => void>();
  private ticketListeners = new Set<(k: TicketKind) => void>();
  private events: EventStream | null = null;
  /** Every message seen, with its file state: one not in here is new. */
  private seen = new Map<ItemId, string | null>();
  private dirty = new Set<ItemId>();
  private dirtyAll = false;
  private draining: Promise<void> | null = null;
  private wasList = false;
  private disposed = false;

  constructor(
    readonly backend: Backend,
    options: StoreOptions = {},
  ) {
    this.serviceCheckMs = options.serviceCheckMs ?? SERVICE_CHECK_MS;
    this.serviceDownAfterMs = options.serviceDownAfterMs ?? SERVICE_DOWN_AFTER_MS;
  }

  // -------------------------------------------------------- subscribing

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  onNotice(listener: (n: Notice) => void): () => void {
    this.noticeListeners.add(listener);
    return () => this.noticeListeners.delete(listener);
  }

  /** A code the add-device page shows was used or voided: it makes a new one. */
  onTicketSpent(listener: (k: TicketKind) => void): () => void {
    this.ticketListeners.add(listener);
    return () => this.ticketListeners.delete(listener);
  }

  private notify(): void {
    if (this.disposed) return;
    for (const l of [...this.listeners]) l();
  }

  private emitNotice(n: Notice): void {
    for (const l of [...this.noticeListeners]) l(n);
  }

  // ------------------------------------------------------------ derived

  get members(): Member[] {
    return this.circle?.members ?? [];
  }

  get others(): Member[] {
    return this.members.filter((m) => !m.is_self);
  }

  /** The main screen is a conversation list: two or more other devices. */
  get listMode(): boolean {
    return this.others.length >= 2;
  }

  /** The conversation on screen: `openScope` in list mode, otherwise everything. */
  get shownScope(): Scope | null {
    return this.listMode ? this.openScope : EVERYTHING;
  }

  /** Nothing here yet and nobody to talk to: the first-run pairing screen. */
  get firstRun(): boolean {
    return this.others.length === 0 && this.conversations.every((c) => c.last === null) && this.openItems.length === 0;
  }

  member(id: DeviceId): Member | undefined {
    return this.others.find((m) => m.id === id);
  }

  isSelf(id: DeviceId): boolean {
    return this.self?.id === id;
  }

  /** Another current device is called `name` (see `sameDeviceName`). */
  nameUsedByOther(name: string): boolean {
    return this.others.some((m) => sameDeviceName(m.name, name));
  }

  /** A device's name, also after it has left (from what still carries it). */
  nameOf(id: DeviceId): string | null {
    if (this.isSelf(id)) return this.self!.name;
    const m = this.member(id);
    if (m) return m.name;
    for (const c of this.conversations) {
      if (scopeDevice(c.scope) === id && c.name) return c.name;
    }
    for (const item of this.openItems) {
      if (authorOf(item.id) === id && item.author_name) return item.author_name;
      for (const r of item.recipients) if (r.device === id && r.name) return r.name;
    }
    return null;
  }

  /** Which conversation an item belongs to on the main screen. */
  conversationOf(item: TimelineItem): Scope {
    if (!this.listMode) return EVERYTHING;
    if (item.to_all) return ALL_DEVICES;
    if (!item.is_mine) return withDevice(authorOf(item.id));
    const to = otherRecipients(item);
    return to.length === 0 ? ALL_DEVICES : withDevice(to[0].device);
  }

  /** Who a message written in `scope` goes to; null when nothing can be sent there. */
  targetFor(scope: Scope): SendTo | null {
    const others = this.others;
    if (scope.kind === 'all') return others.length === 0 ? null : { kind: 'all' };
    if (scope.kind === 'everything') {
      if (others.length === 0) return null;
      return others.length === 1 ? { kind: 'devices', devices: [others[0].id] } : { kind: 'all' };
    }
    return this.member(scope.device) ? { kind: 'devices', devices: [scope.device] } : null;
  }

  /** The devices messages can be forwarded to: those that neither sent nor were sent any of them. */
  forwardTargets(items: TimelineItem[]): Member[] {
    const parties = new Set(items.flatMap((i) => [authorOf(i.id), ...i.recipients.map((r) => r.device)]));
    return this.others.filter((m) => !parties.has(m.id));
  }

  unreadOf(scope: Scope): number {
    return this.unread.get(scopeKey(scope)) ?? 0;
  }

  /** Bytes per second of a running download, 0 when unknown. */
  rateOf(id: ItemId): number {
    return this.rates.get(id)?.perSecond ?? 0;
  }

  /** Running uploads of one item, one per receiving device. */
  uploadsOf(id: ItemId): Upload[] {
    return [...this.uploads.values()].filter((u) => u.item === id);
  }

  /** The plan that covers this device now; it ends by the clock, without an event. */
  get plan(): Plan | null {
    return this.lastPlan && this.lastPlan.expires_at_ms > Date.now() ? this.lastPlan : null;
  }

  /** Largest file this browser can send or receive. */
  get maxFileBytes(): number {
    return Math.max(WEB_MAX_FILE_BYTES, this.plan?.relay_file_cap ?? 0);
  }

  /** Any transfer under way: closing the page would interrupt it. */
  get busy(): boolean {
    if (this.uploads.size > 0 || this.preparing.size > 0) return true;
    return this.openItems.some(
      (i) => i.kind === 'file' && (i.state === 'downloading' || i.state === 'queued'),
    );
  }

  // -------------------------------------------------------------- start

  async init(options: StartOptions): Promise<void> {
    this.phase = 'starting';
    this.startError = null;
    this.notify();
    try {
      await this.backend.start(options);
      // Subscribe before the first read so nothing in between is missed.
      this.events = this.backend.events();
      void this.pump(this.events);
      this.self = await this.backend.device();
      this.circle = await this.backend.circle();
      this.lastPlan = await this.backend.plan();
      for (const u of await this.backend.uploads()) this.uploads.set(u.upload_id, u);
      for (const r of await this.backend.pendingPairingRequests()) this.addRequest(r);
      this.wasList = this.listMode;
      await this.reloadAll(false);
      this.phase = 'ready';
      this.watchService();
    } catch (e) {
      this.phase = 'failed';
      this.startError = e instanceof BackendError ? e : new BackendError('io', String(e));
    }
    this.notify();
  }

  async dispose(): Promise<void> {
    this.disposed = true;
    this.stopWatchingService();
    this.events?.close();
    await this.backend.shutdown();
  }

  // ---------------------------------------------- reaching the service

  /**
   * Asks `relayConnected()` every `serviceCheckMs`. Only an unbroken run of
   * failures lasting `serviceDownAfterMs` sets `serviceDown` (start-up and
   * brief reconnects stay quiet); the first success clears it.
   */
  private watchService(): void {
    this.stopWatchingService();
    this.serviceDownSince = null;
    this.serviceTimer = setInterval(() => void this.checkService(), this.serviceCheckMs);
  }

  private stopWatchingService(): void {
    if (this.serviceTimer) clearInterval(this.serviceTimer);
    this.serviceTimer = null;
    this.serviceDownSince = null;
    if (this.serviceDown) {
      this.serviceDown = false;
      this.notify();
    }
  }

  /** One check (also called by tests). */
  async checkService(now = Date.now()): Promise<void> {
    if (this.serviceChecking) return;
    this.serviceChecking = true;
    let connected: boolean;
    try {
      connected = await this.backend.relayConnected();
    } catch {
      return; // the node is stopping or restarting: no verdict
    } finally {
      this.serviceChecking = false;
    }
    if (connected) {
      this.serviceDownSince = null;
    } else if (this.serviceDownSince === null) {
      this.serviceDownSince = now;
    }
    const down = this.serviceDownSince !== null && now - this.serviceDownSince >= this.serviceDownAfterMs;
    if (down !== this.serviceDown) {
      this.serviceDown = down;
      this.notify();
    }
  }

  private async pump(stream: EventStream): Promise<void> {
    for await (const event of stream) {
      try {
        this.onEvent(event);
      } catch (e) {
        console.error('event handling failed', e);
      }
    }
  }

  // ------------------------------------------------------------- events

  private onEvent(event: NodeEvent): void {
    switch (event.event) {
      case 'timeline_changed':
        this.markDirty(event.item);
        break;
      case 'transfer_progress':
        this.applyProgress(event);
        break;
      case 'peer_state':
        this.applyPeerState(event.device, event.state);
        break;
      case 'send_preparing':
        if (event.files_done >= event.files_total && event.bytes_done >= event.bytes_total) {
          this.preparing.delete(event.send_id);
        } else {
          this.preparing.set(event.send_id, {
            filesDone: event.files_done,
            filesTotal: event.files_total,
            bytesDone: event.bytes_done,
            bytesTotal: event.bytes_total,
          });
        }
        this.notify();
        break;
      case 'upload_progress':
        if (event.state === 'sending') {
          this.uploads.set(event.upload_id, {
            upload_id: event.upload_id,
            item: event.item,
            peer: event.peer,
            bytes_sent: event.bytes_sent,
            total: event.total,
            path: event.path,
          });
        } else {
          this.uploads.delete(event.upload_id);
        }
        this.notify();
        break;
      case 'circle_changed':
        void this.reloadCircle();
        break;
      case 'plan_changed':
        void this.reloadPlan();
        break;
      case 'pairing_request': {
        const { event: _tag, ...request } = event;
        this.addRequest(request);
        this.notify();
        break;
      }
      case 'paired':
        this.emitNotice({ kind: 'paired', name: event.name });
        void this.reloadCircle();
        break;
      case 'ticket_spent':
        for (const l of [...this.ticketListeners]) l(event.kind);
        break;
      case 'relay_confirm_needed':
        // Nothing pops up: the file's entry asks (its state is need_relay_confirm).
        break;
      case 'error':
        if (event.code === 'removed_from_circle') {
          this.removedAlert = true;
          void this.reloadCircle();
          this.notify();
        } else {
          this.emitNotice({ kind: 'error', code: event.code, message: event.message });
        }
        break;
      case 'lagged':
        this.markDirty(null);
        void this.reloadCircle();
        void this.reloadPlan();
        break;
      case 'storage_warning':
        break;
    }
  }

  private addRequest(r: PairingRequestInfo): void {
    if (!this.pairingRequests.some((x) => x.request_id === r.request_id)) {
      this.pairingRequests = [...this.pairingRequests, r];
    }
  }

  private applyProgress(e: Extract<NodeEvent, { event: 'transfer_progress' }>): void {
    if (e.state === 'downloading') {
      const now = Date.now();
      const prev = this.rates.get(e.item);
      if (!prev) {
        this.rates.set(e.item, { bytes: e.bytes_done, at: now, perSecond: 0 });
      } else if (now - prev.at >= 150) {
        const instant = ((e.bytes_done - prev.bytes) * 1000) / (now - prev.at);
        const perSecond = prev.perSecond === 0 ? instant : prev.perSecond * 0.7 + instant * 0.3;
        this.rates.set(e.item, { bytes: e.bytes_done, at: now, perSecond: Math.max(0, perSecond) });
        if (isSlow(e.path) && perSecond > 0) this.lastSlowRate = perSecond;
      }
    } else {
      this.rates.delete(e.item);
    }
    const index = this.openItems.findIndex((i) => i.id === e.item);
    if (index < 0) return;
    const current = this.openItems[index];
    if (current.kind !== 'file') return;
    const next = [...this.openItems];
    next[index] = { ...current, state: e.state, bytes_done: e.bytes_done, path: e.path };
    this.openItems = next;
    this.notify();
  }

  private applyPeerState(device: DeviceId, state: ConnState): void {
    const circle = this.circle;
    if (!circle) return;
    this.circle = { members: circle.members.map((m) => (m.id === device ? { ...m, state } : m)) };
    this.notify();
  }

  private async reloadPlan(): Promise<void> {
    try {
      this.lastPlan = await this.backend.plan();
    } catch {
      return;
    }
    this.notify();
  }

  private async reloadCircle(): Promise<void> {
    try {
      this.circle = await this.backend.circle();
      this.self = await this.backend.device();
    } catch {
      return;
    }
    // Read before anything is shown: the lists take their rows from the conversations.
    await this.reloadConversations();
    this.notify();
    // A device added or removed can turn the main screen into a list, or back.
    if (this.listMode !== this.wasList) {
      this.wasList = this.listMode;
      if (!this.listMode) this.openScope = null;
      this.markDirty(null);
    }
  }

  // ----------------------------------------------------- timeline state

  private markDirty(id: ItemId | null): void {
    if (id === null) this.dirtyAll = true;
    else this.dirty.add(id);
    if (!this.draining) this.draining = this.drain().finally(() => (this.draining = null));
  }

  /** Applies changes one batch at a time, so a burst of events costs one pass. */
  private async drain(): Promise<void> {
    while (this.dirtyAll || this.dirty.size > 0) {
      const arrivals: TimelineItem[] = [];
      try {
        if (this.dirtyAll) {
          this.dirtyAll = false;
          this.dirty.clear();
          await this.reloadAll(true, arrivals);
        } else {
          const ids = [...this.dirty];
          this.dirty.clear();
          for (const id of ids) await this.refreshItem(id, arrivals);
          await this.reloadConversations();
        }
      } catch (e) {
        if (!(e instanceof BackendError)) throw e;
        return; // the node is stopping; the next event reads again
      }
      this.announce(arrivals);
      this.notify();
    }
  }

  /** Settles once every change seen so far is applied (tests). */
  async settled(): Promise<void> {
    while (this.draining) await this.draining;
  }

  private async reloadAll(announce: boolean, arrivals?: TimelineItem[]): Promise<void> {
    // The newest page of everything: what decides which messages are new.
    const page = await this.backend.timeline(EVERYTHING, null, PAGE);
    for (const item of page) this.note(item, announce ? arrivals : undefined);
    await this.reloadOpen();
    await this.reloadConversations();
  }

  private async reloadOpen(): Promise<void> {
    const scope = this.shownScope;
    if (!scope) {
      this.openItems = [];
      this.openHasOlder = false;
      return;
    }
    const want = Math.max(PAGE, this.openItems.length + 8);
    const page = await this.backend.timeline(scope, null, want + 1);
    if (!sameScope(scope, this.shownScope)) return; // another one was opened meanwhile
    this.openHasOlder = page.length > want;
    const fresh = page.slice(0, want).reverse();
    for (const item of fresh) this.note(item, undefined);
    this.openItems = fresh;
  }

  private async reloadConversations(): Promise<void> {
    try {
      this.conversations = await this.backend.conversations();
    } catch {
      return;
    }
    this.notify();
  }

  private async refreshItem(id: ItemId, arrivals: TimelineItem[]): Promise<void> {
    const fresh = await this.backend.item(id);
    if (fresh) this.note(fresh, arrivals);
    else this.rates.delete(id);
    const scope = this.shownScope;
    if (scope) this.openItems = merged(this.openItems, id, fresh, scope, this.openHasOlder, this.self?.id ?? null);
  }

  /** Remembers an item; with `arrivals`, a message from another device not seen before is new. */
  private note(item: TimelineItem, arrivals?: TimelineItem[]): void {
    const known = this.seen.has(item.id);
    const before = this.seen.get(item.id);
    const state = item.kind === 'file' ? item.state : null;
    this.seen.set(item.id, state);
    if (!arrivals) return;
    if (!known) {
      if (!item.is_mine && !this.isSelf(authorOf(item.id))) arrivals.push(item);
    } else if (item.kind === 'file' && state === 'done' && before !== 'done') {
      this.emitNotice({ kind: 'downloaded', item });
    }
  }

  /** One notice per conversation; one not on screen counts them as unread. */
  private announce(arrivals: TimelineItem[]): void {
    if (arrivals.length === 0) return;
    const byScope = new Map<string, { scope: Scope; items: TimelineItem[] }>();
    for (const item of arrivals) {
      const scope = this.conversationOf(item);
      const key = scopeKey(scope);
      const entry = byScope.get(key) ?? { scope, items: [] };
      entry.items.push(item);
      byScope.set(key, entry);
    }
    for (const [key, { scope, items }] of byScope) {
      items.sort((a, b) => compareItemIds(a.id, b.id));
      if (this.listMode && !sameScope(scope, this.openScope)) {
        this.unread.set(key, (this.unread.get(key) ?? 0) + items.length);
      }
      this.emitNotice({ kind: 'incoming', items, scope });
    }
  }

  // ------------------------------------------------------ conversations

  async openConversation(scope: Scope): Promise<void> {
    if (this.listMode && !sameScope(this.openScope, scope)) {
      this.openScope = scope;
      this.openItems = [];
      this.openHasOlder = false;
    }
    this.unread.delete(scopeKey(scope));
    this.notify();
    try {
      await this.reloadOpen();
    } catch {
      return;
    }
    this.notify();
  }

  /** Pins a conversation to the top of the list on this device, or unpins it. */
  async setPinned(scope: Scope, pinned: boolean): Promise<void> {
    await this.backend.setPinned(scope, pinned);
    await this.reloadConversations();
  }

  /** Back to the list (phones). */
  closeConversation(): void {
    if (!this.openScope) return;
    this.openScope = null;
    this.openItems = [];
    this.openHasOlder = false;
    this.notify();
  }

  async loadOlder(): Promise<void> {
    const scope = this.shownScope;
    const oldest = this.openItems[0];
    if (!scope || !oldest || !this.openHasOlder || this.loadingOlder) return;
    this.loadingOlder = true;
    this.notify();
    try {
      const page = await this.backend.timeline(scope, oldest.id, PAGE + 1);
      if (!sameScope(scope, this.shownScope)) return;
      this.openHasOlder = page.length > PAGE;
      const older = page.slice(0, PAGE).reverse();
      for (const item of older) this.note(item, undefined);
      const have = new Set(this.openItems.map((i) => i.id));
      this.openItems = [...older.filter((i) => !have.has(i.id)), ...this.openItems];
    } catch {
      // Not found (deleted meanwhile): the next change reloads.
    } finally {
      this.loadingOlder = false;
      this.notify();
    }
  }

  dismissRemovedAlert(): void {
    this.removedAlert = false;
    this.notify();
  }

  // ------------------------------------------------------------ actions

  async sendText(text: string, scope: Scope): Promise<void> {
    const to = this.targetFor(scope);
    if (!to) throw new BackendError('no_recipients', 'nothing can be sent here');
    await this.backend.sendText(text, to);
  }

  async sendFiles(files: File[], scope: Scope): Promise<void> {
    const to = this.targetFor(scope);
    if (!to) throw new BackendError('no_recipients', 'nothing can be sent here');
    await this.backend.sendFiles(files, to);
  }

  /** Sends what messages hold (a text, or files as one batch) as new messages to `devices`. */
  async forward(items: TimelineItem[], devices: DeviceId[]): Promise<void> {
    // Several devices that are all there are: a message to all devices.
    const all = devices.length > 1 && this.others.every((m) => devices.includes(m.id));
    const to: SendTo = all ? { kind: 'all' } : { kind: 'devices', devices };
    const files = items.filter(isFile).map((f) => f.id);
    if (files.length > 0) await this.backend.forwardFiles(files, to);
    for (const item of items) if (item.kind === 'text') await this.backend.sendText(item.text, to);
  }

  download(id: ItemId): Promise<void> {
    return this.backend.download(id);
  }

  cancel(id: ItemId): Promise<void> {
    return this.backend.cancel(id);
  }

  confirmRelay(id: ItemId, allow: boolean): Promise<void> {
    return this.backend.confirmRelay(id, allow);
  }

  delete(id: ItemId): Promise<void> {
    return this.backend.delete(id);
  }

  deleteEverywhere(id: ItemId): Promise<void> {
    return this.backend.deleteEverywhere(id);
  }

  openFile(id: ItemId): Promise<File> {
    return this.backend.openFile(id);
  }

  markExported(ids: ItemId[]): Promise<void> {
    return this.backend.markExported(ids);
  }

  createPairingTicket(kind: TicketKind): Promise<string> {
    return this.backend.createPairingTicket(kind);
  }

  voidPairingTickets(): Promise<void> {
    return this.backend.voidPairingTickets();
  }

  /** Pairs with the device whose code was pasted; `pairing` is set while it runs. */
  pair(ticket: string): Promise<void> {
    const run = this.backend.pair(ticket.trim()).finally(() => {
      if (this.pairing === run) this.pairing = null;
      this.notify();
    });
    this.pairing = run;
    this.notify();
    return run;
  }

  async respondPairing(request: PairingRequestInfo, accept: boolean): Promise<void> {
    this.pairingRequests = this.pairingRequests.filter((r) => r.request_id !== request.request_id);
    this.notify();
    try {
      await this.backend.respondPairing(request.request_id, accept);
    } catch (e) {
      // Already answered, timed out, or the other device left: nothing to do.
      if (!(e instanceof BackendError && e.code === 'not_found')) throw e;
    }
  }

  async removeMember(id: DeviceId): Promise<void> {
    await this.backend.removeMember(id);
    await this.reloadCircle();
  }

  async rename(name: string): Promise<void> {
    await this.backend.rename(name);
    await this.reloadCircle();
  }

  // ----------------------------------------------------------- settings

  /** Reads the core's settings (Settings shows them). */
  async loadSettings(): Promise<void> {
    try {
      this.settings = await this.backend.settings();
    } catch {
      return;
    }
    this.notify();
  }

  /** "Download automatically" on or off (`withAutoDownload`). */
  async setAutoDownload(on: boolean): Promise<void> {
    const next = withAutoDownload(await this.backend.settings(), on);
    await this.backend.setSettings(next);
    this.settings = next;
    this.notify();
  }

  /** The page is on screen again: whether the devices still answer, and the plan. */
  async checkPresence(): Promise<void> {
    if (this.phase !== 'ready') return;
    await this.backend.checkPresence().catch(() => {}); // stopping: nothing to check
  }

  /** Redeems an activation code: `plan` is then what it results in. */
  async redeemCode(code: string): Promise<void> {
    this.lastPlan = await this.backend.redeemCode(code);
    this.notify();
  }

  /** Reads how much space the kept files take. */
  async refreshStorage(): Promise<void> {
    try {
      this.storage = await this.backend.storageUsage();
      this.storageUnknown = false;
    } catch {
      this.storage = null;
      this.storageUnknown = true;
    }
    this.notify();
  }

  /** `cleanup(rule, dry_run)`; a real one reads the space used again. */
  async cleanup(rule: CleanupRule, dryRun: boolean): Promise<CleanupReport> {
    const report = await this.backend.cleanup(rule, dryRun);
    if (!dryRun) await this.refreshStorage();
    return report;
  }

  /**
   * "Reset this device": leaves the user's devices, then deletes
   * everything this browser keeps for it. The page then starts over as a
   * new device.
   */
  async resetDevice(options: StartOptions): Promise<void> {
    try {
      await this.backend.leaveCircle();
    } catch (e) {
      // Leaving is best effort (the others learn of it through their
      // mailboxes); the local data goes either way.
      console.warn('leave failed', e);
    }
    this.events?.close();
    this.events = null;
    this.stopWatchingService();
    await this.backend.reset();
    this.self = null;
    this.circle = null;
    this.conversations = [];
    this.openScope = null;
    this.openItems = [];
    this.openHasOlder = false;
    this.unread.clear();
    this.pairingRequests = [];
    this.uploads.clear();
    this.preparing.clear();
    this.removedAlert = false;
    this.settings = null;
    this.lastPlan = null;
    this.storage = null;
    this.storageUnknown = false;
    this.seen.clear();
    this.rates.clear();
    await this.init(options);
  }
}

/**
 * Two device names a person would take for the same: equal once trimmed,
 * without direction controls, in the same Unicode form and ignoring case.
 */
export function sameDeviceName(a: string, b: string): boolean {
  const norm = (s: string): string => withoutBidiControls(s).trim().normalize('NFC').toLocaleLowerCase();
  const x = norm(a);
  return x !== '' && x === norm(b);
}

const MiB = 1024 * 1024;

/**
 * What "Download automatically" sets when switched on: the core's own
 * default for a browser (`load_settings`), so on is the same as never
 * having touched it.
 */
export const WEB_AUTO_DOWNLOAD_LIMIT = 20 * MiB;

/** "Download automatically" is on: some files download by themselves. */
export function autoDownloadOn(s: Settings): boolean {
  return autoDownloadUpTo(s, WEB_MAX_FILE_BYTES) > 0;
}

/**
 * Files up to this size download by themselves in a browser. Every transfer
 * of a browser is on the shared relay, so besides the automatic download
 * limit the slow-link rule (`slow_files`: larger files wait for the user)
 * and the shared relay's cap (`cap`: `AppStore.maxFileBytes`) apply.
 */
export function autoDownloadUpTo(s: Settings, cap: number): number {
  const limit = s.auto_download_limit ?? Infinity;
  const slow = s.slow_files === 'never' ? 0 : s.slow_files === 'unlimited' ? Infinity : s.slow_files;
  return Math.min(limit, slow, cap);
}

/** `s` with "Download automatically" switched on (the browser default) or off (0: never). */
export function withAutoDownload(s: Settings, on: boolean): Settings {
  return { ...s, auto_download_limit: on ? WEB_AUTO_DOWNLOAD_LIMIT : 0 };
}

/**
 * `list` with `id` replaced by `fresh`; inserted in timeline order when it
 * is new to `scope` (unless it is older than a page that has more before
 * it), or taken out.
 */
export function merged(
  list: TimelineItem[],
  id: ItemId,
  fresh: TimelineItem | null,
  scope: Scope,
  more: boolean,
  self: DeviceId | null,
): TimelineItem[] {
  const index = list.findIndex((i) => i.id === id);
  if (!fresh || !scopeIncludes(scope, fresh, self)) {
    return index < 0 ? list : list.filter((_, i) => i !== index);
  }
  if (index >= 0) {
    const next = [...list];
    next[index] = fresh;
    return next;
  }
  if (more && list.length > 0 && compareItemIds(fresh.id, list[0].id) < 0) return list;
  let at = list.length;
  while (at > 0 && compareItemIds(list[at - 1].id, fresh.id) > 0) at--;
  return [...list.slice(0, at), fresh, ...list.slice(at)];
}
