// An in-memory `Backend` for UI work and tests: a few simulated devices,
// message history, transfers with progress at the speed of the free relay,
// pairing that succeeds after a moment, and hooks to trigger the special
// states (see `FakeControls`).
//
// Only development builds and tests import this file (app-entry.ts loads it
// behind `import.meta.env.DEV`); a production bundle does not contain it.

import {
  BackendError,
  type Backend,
  type Circle,
  type CleanupReport,
  type CleanupRule,
  type ConnState,
  type Conversation,
  type DeliveryState,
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
  type Platform,
  type Recipient,
  type Scope,
  type SendTo,
  type Settings,
  type StartOptions,
  type StorageUsage,
  type TextItem,
  type TicketKind,
  type TimelineItem,
  type Upload,
} from './backend';
import { EventHub } from './events';
import { authorOf, compareItemIds, scopeIncludes, scopeKey } from './model';

const KiB = 1024;
const MiB = 1024 * KiB;

/** The free relay's speed limit, as the server enforces it. */
export const FAKE_RELAY_RATE = 128 * KiB;
/** `Tuning::default_slow_file_limit`: larger files ask first on a slow link. */
const SLOW_ASK_ABOVE = 10 * MiB;
/** `Tuning::shared_relay_file_cap`. */
const RELAY_CAP = 100 * MiB;
/** What a code redeemed here gives. */
const PLAN_DAYS = 30;
const PLAN_RELAY_CAP = 1024 * MiB;
/** Phones' (and the web device's) automatic download limit. */
const AUTO_DOWNLOAD = 20 * MiB;

export type FakeScenario = 'paired' | 'fresh' | 'start_failed' | 'locked';

export interface FakeOptions {
  scenario?: FakeScenario;
  /** Multiplies every delay (tests: 0). Default 1. */
  timeScale?: number;
  /** Multiplies the simulated transfer rate. Default 1. */
  speed?: number;
  /** Seed history and devices for `paired`. Default true. */
  history?: boolean;
}

/** What the development panel (and tests) can make happen. */
export interface FakeControls {
  incomingText(from?: DeviceId, text?: string, toAll?: boolean): void;
  incomingFile(size: number, name?: string, from?: DeviceId): void;
  incomingPictures(count: number, from?: DeviceId): void;
  setPeerState(device: DeviceId, state: ConnState): void;
  pairingRequest(): void;
  /** The phone app scanned the QR code this page shows. */
  qrScanned(): void;
  removedFromCircle(): void;
  backgroundError(code: ErrorCode): void;
  /** FerryBeam's servers out of reach (false) or back (true): `relayConnected()` follows, devices drop and return. */
  setServiceReachable(reachable: boolean): void;
  serviceReachable(): boolean;
  /** The server reports this plan from now on (another device redeemed a code), or none. */
  setPlan(plan: Plan | null): void;
  others(): Member[];
}

interface FakeMember {
  id: DeviceId;
  name: string;
  platform: Platform;
  state: ConnState;
  /** When it joined (the order of `conversations`). */
  joined: number;
}

interface Task {
  timer: ReturnType<typeof setTimeout> | ReturnType<typeof setInterval> | null;
  consent: boolean;
}

const hex = '0123456789abcdef';
function randomHex(n: number): string {
  let s = '';
  for (let i = 0; i < n; i++) s += hex[Math.floor(Math.random() * 16)];
  return s;
}

function randomBase64Url(n: number): string {
  const chars = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
  let s = '';
  for (let i = 0; i < n; i++) s += chars[Math.floor(Math.random() * chars.length)];
  return s;
}

function mimeOf(name: string): string {
  const ext = name.slice(name.lastIndexOf('.') + 1).toLowerCase();
  const map: Record<string, string> = {
    jpg: 'image/jpeg',
    jpeg: 'image/jpeg',
    png: 'image/png',
    gif: 'image/gif',
    webp: 'image/webp',
    pdf: 'application/pdf',
    zip: 'application/zip',
    txt: 'text/plain',
    mp4: 'video/mp4',
    mov: 'video/quicktime',
    xlsx: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  };
  return map[ext] ?? 'application/octet-stream';
}

const clone = <T>(v: T): T => structuredClone(v);

export class FakeBackend implements Backend {
  private readonly hub = new EventHub();
  private readonly timeScale: number;
  private readonly speed: number;
  private scenario: FakeScenario;
  private readonly seedHistory: boolean;

  private started = false;
  private self: FakeMember | null = null;
  private members = new Map<DeviceId, FakeMember>();
  /** Last names of devices that left, for recipients and conversations. */
  private knownNames = new Map<DeviceId, { name: string; platform: Platform }>();
  /** Scope keys of the pinned conversations. */
  private pinned = new Set<string>();
  private items = new Map<ItemId, TimelineItem>();
  private blobs = new Map<ItemId, Blob>();
  private tasks = new Map<ItemId, Task>();
  private uploadsById = new Map<number, Upload>();
  private tickets = new Map<string, TicketKind>();
  private requests: PairingRequestInfo[] = [];
  private nextId = 1;
  private counter = 0;
  private lastQr: string | null = null;
  private reachable = true;
  /** Device states from before the servers went out of reach. */
  private statesBeforeOutage = new Map<DeviceId, ConnState>();
  private settingsValue: Settings = {
    relay_policy: 'default',
    slow_files: SLOW_ASK_ABOVE,
    auto_download_limit: AUTO_DOWNLOAD,
    relay: { mode: 'official' },
    server_url: null,
  };

  private planValue: Plan | null = null;

  constructor(options: FakeOptions = {}) {
    this.scenario = options.scenario ?? 'paired';
    this.timeScale = options.timeScale ?? 1;
    this.speed = options.speed ?? 1;
    this.seedHistory = options.history ?? true;
  }

  // ------------------------------------------------------------ helpers

  private later(ms: number, run: () => void): ReturnType<typeof setTimeout> {
    return setTimeout(run, ms * this.timeScale);
  }

  private wait(ms: number): Promise<void> {
    return new Promise((resolve) => this.later(ms, resolve));
  }

  private emit(event: NodeEvent): void {
    this.hub.emit(event);
  }

  private ensureStarted(): FakeMember {
    if (!this.started || !this.self) throw new BackendError('shutdown', 'node is not running');
    return this.self;
  }

  /** A new item id stamped now (hybrid logical clock: ms << 16 | counter). */
  private stamp(author: DeviceId, at = Date.now()): { id: ItemId; hlc: number; ms: number } {
    const stamp = (BigInt(at) << 16n) | BigInt(this.counter++ & 0xffff);
    return { id: `${author}:${stamp}`, hlc: Number(stamp), ms: at };
  }

  private nameOf(id: DeviceId): { name: string; platform: Platform | null } {
    if (this.self?.id === id) return { name: this.self.name, platform: this.self.platform };
    const m = this.members.get(id);
    if (m) return { name: m.name, platform: m.platform };
    const k = this.knownNames.get(id);
    return k ? { name: k.name, platform: k.platform } : { name: '', platform: null };
  }

  private recipient(id: DeviceId): Recipient {
    const n = this.nameOf(id);
    return { device: id, name: n.name, platform: n.platform, is_self: id === this.self?.id };
  }

  private resolveTo(to: SendTo): DeviceId[] {
    const others = [...this.members.keys()];
    if (others.length === 0) throw new BackendError('no_recipients', 'nobody else to send to');
    if (to.kind === 'all') return others;
    const list = [...new Set(to.devices)].filter((d) => d !== this.self?.id);
    if (list.length === 0) throw new BackendError('no_recipients', 'nobody else to send to');
    for (const d of list) {
      if (!this.members.has(d)) throw new BackendError('not_member', `${d.slice(0, 8)} is not a member`);
    }
    return list;
  }

  /** Re-applies current names (they are resolved when read, as the core does). */
  private present(item: TimelineItem): TimelineItem {
    const out = clone(item);
    const author = authorOf(item.id);
    const n = this.nameOf(author);
    if (n.name) out.author_name = n.name;
    out.recipients = out.recipients.map((r) => {
      const fresh = this.nameOf(r.device);
      return { ...r, name: fresh.name || r.name, platform: fresh.platform ?? r.platform };
    });
    return out;
  }

  private changed(id: ItemId | null): void {
    this.emit({ event: 'timeline_changed', item: id });
  }

  private setDelivery(id: ItemId, device: DeviceId, state: DeliveryState): void {
    const item = this.items.get(id);
    if (!item) return;
    const d = item.deliveries.find((x) => x.device === device);
    if (!d || d.state === state) return;
    const rank = { waiting: 0, sent: 1, delivered: 2, expired: 3, cancelled: 3, refused: 3 };
    if (rank[state] < rank[d.state]) return;
    d.state = state;
    d.updated_ms = Date.now();
    this.changed(id);
  }

  // -------------------------------------------------------------- start

  async start(options: StartOptions): Promise<void> {
    await this.wait(250);
    if (this.scenario === 'start_failed') {
      throw new BackendError('storage', 'incompatible layout (fake)');
    }
    if (this.scenario === 'locked') {
      throw new BackendError('data_dir_locked', 'another tab runs this device (fake)');
    }
    if (this.started) return;
    this.started = true;
    if (!this.self) {
      this.self = { id: randomHex(64), name: options.device_name, platform: 'web', state: 'offline', joined: Date.now() };
      if (this.scenario === 'paired') this.seed();
    }
  }

  async shutdown(): Promise<void> {
    for (const t of this.tasks.values()) if (t.timer) clearTimeout(t.timer as ReturnType<typeof setTimeout>);
    this.tasks.clear();
    this.started = false;
    this.hub.closeAll();
  }

  async reset(): Promise<void> {
    await this.shutdown();
    this.self = null;
    this.members.clear();
    this.knownNames.clear();
    this.pinned.clear();
    this.items.clear();
    this.blobs.clear();
    this.uploadsById.clear();
    this.tickets.clear();
    this.requests = [];
    this.planValue = null;
    this.scenario = 'fresh';
  }

  private seed(): void {
    const self = this.self!;
    const now = Date.now();
    const hour = 3600_000;
    const day = 24 * hour;
    const phone: FakeMember = { id: randomHex(64), name: 'Pixel 8', platform: 'android', state: 'relay', joined: now - 60 * day };
    const mac: FakeMember = { id: randomHex(64), name: 'MacBook Air', platform: 'macos', state: 'relay', joined: now - 90 * day };
    const pc: FakeMember = { id: randomHex(64), name: 'Home PC', platform: 'windows', state: 'offline', joined: now - 30 * day };
    for (const m of [phone, mac, pc]) this.members.set(m.id, m);
    if (!this.seedHistory) return;

    const text = (from: FakeMember | null, body: string, at: number, toAll = false): void => {
      const author = from?.id ?? self.id;
      const s = this.stamp(author, at);
      const to = toAll
        ? [...this.members.keys(), self.id].filter((d) => d !== author)
        : from
          ? [self.id]
          : [phone.id];
      const item: TextItem = {
        kind: 'text',
        id: s.id,
        timestamp_ms: s.ms,
        hlc: s.hlc,
        author_name: from?.name ?? self.name,
        is_mine: !from,
        to_all: toAll,
        recipients: to.map((d) => this.recipient(d)),
        deliveries: from ? [] : to.map((d) => ({ device: d, state: 'delivered' as const, updated_ms: at + 2000 })),
        text: body,
      };
      this.items.set(item.id, item);
    };
    const file = (
      from: FakeMember,
      name: string,
      size: number,
      at: number,
      state: FileItem['state'],
      batch: string | null = null,
    ): void => {
      const s = this.stamp(from.id, at);
      const item: FileItem = {
        kind: 'file',
        id: s.id,
        timestamp_ms: s.ms,
        hlc: s.hlc,
        author_name: from.name,
        is_mine: false,
        to_all: false,
        recipients: [this.recipient(self.id)],
        deliveries: [],
        name,
        size,
        mime: mimeOf(name),
        batch_id: batch,
        rel_path: null,
        state,
        bytes_done: state === 'done' ? size : 0,
        local_path: state === 'done' ? `files/received/${s.id.slice(0, 16)}/${name}` : null,
        internal: state === 'done',
        stored_at_ms: state === 'done' ? at + 4000 : null,
        exported_at_ms: null,
        error: null,
        error_code: null,
        path: 'offline',
        done_path: state === 'done' ? 'relay' : null,
      };
      this.items.set(item.id, item);
    };

    text(mac, 'Notes from the planning call are in the shared folder. I also attached the budget sheet below.', now - 2 * day);
    file(mac, 'Q4 budget.xlsx', 182 * KiB, now - 2 * day + 60_000, 'done');
    text(null, 'Got it, thanks. I will look at it tonight.', now - 2 * day + 600_000);
    text(phone, 'Wi-Fi in the meeting room: Guest-5G / sunflower-42', now - day - 3 * hour, true);
    file(phone, 'IMG_2041.jpg', 2.4 * MiB, now - day - 2 * hour, 'done');
    file(phone, 'Lecture recording.mp4', 46 * MiB, now - day - 2 * hour + 30_000, 'remote');
    text(
      pc,
      'Shopping list\n- oat milk\n- coffee beans (the dark roast)\n- batteries AA x8\n- printer paper\n- dish soap\n- tomatoes\n- basil\n- olive oil\n- rice\n- eggs\n- bread\n- yoghurt\n- apples\n- onions\n- garlic',
      now - 5 * hour,
    );
    text(null, 'Leaving the office now, see you at 7.', now - 40 * 60_000, true);
    text(phone, 'https://example.com/tickets/confirmation?id=8841', now - 12 * 60_000);
  }

  // ------------------------------------------------------------- device

  async device(): Promise<DeviceInfo> {
    const self = this.ensureStarted();
    return { id: self.id, name: self.name, platform: self.platform, relay_url: 'https://relay.ferrybeam.com/', direct_addrs: [] };
  }

  async relayConnected(): Promise<boolean> {
    this.ensureStarted();
    return this.reachable;
  }

  async circle(): Promise<Circle> {
    const self = this.ensureStarted();
    const others = [...this.members.values()].sort((a, b) => a.name.localeCompare(b.name));
    const member = (m: FakeMember, isSelf: boolean): Member => ({
      id: m.id,
      name: m.name,
      platform: m.platform,
      relay_url: 'https://relay.ferrybeam.com/',
      is_self: isSelf,
      state: isSelf ? 'offline' : m.state,
      in_sync: !isSelf && m.state !== 'offline',
      rtt_ms: isSelf || m.state === 'offline' ? null : 84,
    });
    return { members: [member(self, true), ...others.map((m) => member(m, false))] };
  }

  async checkPresence(): Promise<void> {
    this.ensureStarted();
  }

  async rename(name: string): Promise<void> {
    const self = this.ensureStarted();
    const trimmed = name.trim();
    if (!trimmed) throw new BackendError('invalid_argument', 'empty name');
    if (new TextEncoder().encode(trimmed).length > 128) throw new BackendError('too_large', 'name over 128 bytes');
    self.name = trimmed;
    this.emit({ event: 'circle_changed' });
  }

  // ------------------------------------------------------------ pairing

  async createPairingTicket(kind: TicketKind): Promise<string> {
    this.ensureStarted();
    await this.wait(kind === 'qr' ? 300 : 200);
    const ticket = `ferrybeam:pair:${randomBase64Url(196)}`;
    this.tickets.set(ticket, kind);
    if (kind === 'qr') this.lastQr = ticket;
    return ticket;
  }

  async voidPairingTickets(): Promise<void> {
    this.tickets.clear();
    this.lastQr = null;
  }

  async pair(ticket: string): Promise<void> {
    this.ensureStarted();
    const t = ticket.trim();
    if (!t.startsWith('ferrybeam:pair:') || t.length < 40) {
      throw new BackendError('invalid_ticket', 'not a pairing ticket');
    }
    if (this.tickets.has(t)) throw new BackendError('invalid_argument', 'ticket created by this device');
    await this.wait(1600);
    if (!this.reachable) throw new BackendError('pairing_unreachable', 'servers out of reach (fake)');
    // Codes containing these words fail, to show the error wording.
    if (t.includes('expired')) throw new BackendError('ticket_expired', 'ticket expired');
    if (t.includes('unreachable')) throw new BackendError('pairing_unreachable', 'no path to the device');
    this.join({ name: 'Galaxy Tab', platform: 'android' });
  }

  private join(who: { name: string; platform: Platform }): FakeMember {
    const m: FakeMember = { id: randomHex(64), name: who.name, platform: who.platform, state: 'relay', joined: Date.now() };
    this.members.set(m.id, m);
    this.emit({ event: 'paired', device: m.id, name: m.name });
    this.emit({ event: 'circle_changed' });
    this.emit({ event: 'peer_state', device: m.id, state: 'relay' });
    return m;
  }

  async pendingPairingRequests(): Promise<PairingRequestInfo[]> {
    return clone(this.requests);
  }

  async respondPairing(requestId: number, accept: boolean): Promise<void> {
    const index = this.requests.findIndex((r) => r.request_id === requestId);
    if (index < 0) throw new BackendError('not_found', 'no such request');
    const [request] = this.requests.splice(index, 1);
    if (accept) this.later(500, () => this.join({ name: request.name, platform: request.platform }));
  }

  async removeMember(id: DeviceId): Promise<void> {
    this.ensureStarted();
    if (id === this.self?.id) return this.leaveCircle();
    await this.wait(700);
    this.dropMember(id);
    this.emit({ event: 'circle_changed' });
  }

  private dropMember(id: DeviceId): void {
    const m = this.members.get(id);
    if (!m) return;
    this.knownNames.set(id, { name: m.name, platform: m.platform });
    this.members.delete(id);
    for (const item of this.items.values()) {
      for (const d of item.deliveries) {
        if (d.device === id && (d.state === 'waiting' || d.state === 'sent')) {
          d.state = 'cancelled';
          d.updated_ms = Date.now();
        }
      }
    }
    this.changed(null);
  }

  async leaveCircle(): Promise<void> {
    this.ensureStarted();
    await this.wait(400);
    for (const id of [...this.members.keys()]) this.dropMember(id);
    this.emit({ event: 'circle_changed' });
  }

  // ------------------------------------------------------------ sending

  async sendText(text: string, to: SendTo): Promise<ItemId> {
    const self = this.ensureStarted();
    if (!text.trim()) throw new BackendError('invalid_argument', 'empty text');
    if (new TextEncoder().encode(text).length > MiB) throw new BackendError('too_large', 'text over 1 MiB');
    const devices = this.resolveTo(to);
    const s = this.stamp(self.id);
    const item: TextItem = {
      kind: 'text',
      id: s.id,
      timestamp_ms: s.ms,
      hlc: s.hlc,
      author_name: self.name,
      is_mine: true,
      to_all: to.kind === 'all',
      recipients: devices.map((d) => this.recipient(d)),
      deliveries: devices.map((d) => ({ device: d, state: 'waiting', updated_ms: s.ms })),
      text,
    };
    this.items.set(item.id, item);
    this.changed(item.id);
    for (const d of devices) this.deliverText(item.id, d);
    return item.id;
  }

  private deliverText(id: ItemId, device: DeviceId): void {
    const online = this.members.get(device)?.state !== 'offline';
    this.later(online ? 450 : 900, () => this.setDelivery(id, device, online ? 'delivered' : 'sent'));
  }

  async sendFiles(files: File[], to: SendTo): Promise<ItemId[]> {
    const self = this.ensureStarted();
    if (files.length === 0) throw new BackendError('invalid_argument', 'no files');
    const devices = this.resolveTo(to);
    const sendId = this.nextId++;
    const bytesTotal = files.reduce((n, f) => n + f.size, 0);
    // Copying into the browser's storage and hashing: progress, then items.
    let done = 0;
    for (const [i, f] of files.entries()) {
      this.emit({
        event: 'send_preparing',
        send_id: sendId,
        files_done: i,
        files_total: files.length,
        bytes_done: done,
        bytes_total: bytesTotal,
      });
      await this.wait(Math.min(1500, 150 + f.size / (40 * MiB) * 1000));
      done += f.size;
    }
    this.emit({
      event: 'send_preparing',
      send_id: sendId,
      files_done: files.length,
      files_total: files.length,
      bytes_done: bytesTotal,
      bytes_total: bytesTotal,
    });
    const batch = files.length > 1 ? randomHex(32) : null;
    const ids: ItemId[] = [];
    for (const f of files) {
      const s = this.stamp(self.id);
      const item: FileItem = {
        kind: 'file',
        id: s.id,
        timestamp_ms: s.ms,
        hlc: s.hlc,
        author_name: self.name,
        is_mine: true,
        to_all: to.kind === 'all',
        recipients: devices.map((d) => this.recipient(d)),
        deliveries: devices.map((d) => ({ device: d, state: 'waiting', updated_ms: s.ms })),
        name: f.name,
        size: f.size,
        mime: f.type || mimeOf(f.name),
        batch_id: batch,
        rel_path: null,
        state: 'local',
        bytes_done: f.size,
        local_path: `files/sent/${randomHex(16)}/${f.name}`,
        internal: true,
        stored_at_ms: s.ms,
        exported_at_ms: null,
        error: null,
        error_code: null,
        path: 'offline',
        done_path: null,
      };
      this.items.set(item.id, item);
      this.blobs.set(item.id, f);
      ids.push(item.id);
      this.changed(item.id);
      for (const d of devices) this.offerFile(item.id, d);
    }
    return ids;
  }

  async forwardFiles(ids: ItemId[], to: SendTo): Promise<ItemId[]> {
    return this.sendFiles(await Promise.all(ids.map((id) => this.openFile(id))), to);
  }

  /** The recipient learns of the file; small ones it fetches at once. */
  private offerFile(id: ItemId, device: DeviceId): void {
    const peer = this.members.get(device);
    if (!peer || peer.state === 'offline') {
      this.later(900, () => this.setDelivery(id, device, 'sent'));
      return;
    }
    this.later(500, () => {
      this.setDelivery(id, device, 'sent');
      const item = this.items.get(id);
      if (item?.kind === 'file' && item.size <= SLOW_ASK_ABOVE) this.simulateUpload(id, device);
    });
  }

  private simulateUpload(id: ItemId, device: DeviceId): void {
    const item = this.items.get(id);
    if (item?.kind !== 'file') return;
    const upload: Upload = { upload_id: this.nextId++, item: id, peer: device, bytes_sent: 0, total: item.size, path: 'relay' };
    this.uploadsById.set(upload.upload_id, upload);
    const tick = (): void => {
      const u = this.uploadsById.get(upload.upload_id);
      if (!u) return;
      if (!this.items.has(id) || this.members.get(device)?.state === 'offline') {
        this.uploadsById.delete(u.upload_id);
        this.emit({ event: 'upload_progress', upload_id: u.upload_id, item: id, peer: device, state: 'aborted', bytes_sent: u.bytes_sent, total: u.total, path: 'relay' });
        return;
      }
      u.bytes_sent = Math.min(u.total, u.bytes_sent + FAKE_RELAY_RATE * this.speed * 0.5);
      const finished = u.bytes_sent >= u.total;
      if (finished) this.uploadsById.delete(u.upload_id);
      this.emit({
        event: 'upload_progress',
        upload_id: u.upload_id,
        item: id,
        peer: device,
        state: finished ? 'done' : 'sending',
        bytes_sent: u.bytes_sent,
        total: u.total,
        path: 'relay',
      });
      if (finished) this.setDelivery(id, device, 'delivered');
      else this.later(500, tick);
    };
    this.emit({ event: 'upload_progress', upload_id: upload.upload_id, item: id, peer: device, state: 'sending', bytes_sent: 0, total: item.size, path: 'relay' });
    this.later(500, tick);
  }

  // ----------------------------------------------------------- timeline

  async timeline(scope: Scope, before?: ItemId | null, limit = 50): Promise<TimelineItem[]> {
    const self = this.ensureStarted();
    let list = [...this.items.values()].filter((i) => scopeIncludes(scope, i, self.id));
    list.sort((a, b) => compareItemIds(b.id, a.id));
    if (before) {
      if (!this.items.has(before)) throw new BackendError('not_found', 'before is not held here');
      list = list.filter((i) => compareItemIds(i.id, before) < 0);
    }
    return list.slice(0, Math.max(1, Math.min(500, limit))).map((i) => this.present(i));
  }

  async item(id: ItemId): Promise<TimelineItem | null> {
    this.ensureStarted();
    const item = this.items.get(id);
    return item ? this.present(item) : null;
  }

  async conversations(): Promise<Conversation[]> {
    const self = this.ensureStarted();
    const newest = (scope: Scope): TimelineItem | null => {
      let best: TimelineItem | null = null;
      for (const i of this.items.values()) {
        if (scopeIncludes(scope, i, self.id) && (!best || compareItemIds(i.id, best.id) > 0)) best = i;
      }
      return best ? this.present(best) : null;
    };
    const rows: Conversation[] = [];
    const allLast = newest({ kind: 'all' });
    if (allLast || this.members.size >= 2) {
      const scope: Scope = { kind: 'all' };
      const pinned = this.pinned.has(scopeKey(scope));
      rows.push({ scope, name: '', platform: null, is_member: true, pinned, last: allLast });
    }
    const devices = new Set<DeviceId>(this.members.keys());
    for (const i of this.items.values()) {
      if (i.to_all) continue;
      const a = authorOf(i.id);
      if (a !== self.id) devices.add(a);
      else for (const r of i.recipients) if (!r.is_self) devices.add(r.device);
    }
    for (const d of devices) {
      const scope: Scope = { kind: 'with', device: d };
      const n = this.nameOf(d);
      const is_member = this.members.has(d);
      const pinned = is_member && this.pinned.has(scopeKey(scope));
      rows.push({ scope, name: n.name, platform: n.platform, is_member, pinned, last: newest(scope) });
    }
    // The core's order (docs/architecture/messaging.md).
    const group = (c: Conversation): number => (!c.is_member ? 3 : c.last ? 0 : c.scope.kind === 'all' ? 2 : 1);
    const joined = (c: Conversation): number => (c.scope.kind === 'with' && this.members.get(c.scope.device)?.joined) || 0;
    return rows.sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
      if (group(a) !== group(b)) return group(a) - group(b);
      if (a.last && b.last) return compareItemIds(b.last.id, a.last.id);
      return joined(b) - joined(a) || a.name.localeCompare(b.name);
    });
  }

  async setPinned(scope: Scope, pinned: boolean): Promise<void> {
    if (!pinned) {
      this.pinned.delete(scopeKey(scope));
      return;
    }
    if (scope.kind === 'with' && !this.members.has(scope.device)) {
      throw new BackendError('not_member', 'not one of the devices');
    }
    this.pinned.add(scopeKey(scope));
  }

  async uploads(): Promise<Upload[]> {
    return clone([...this.uploadsById.values()]);
  }

  // ---------------------------------------------------------- downloads

  private file(id: ItemId): FileItem {
    const item = this.items.get(id);
    if (!item) throw new BackendError('not_found', 'no such item');
    if (item.kind !== 'file') throw new BackendError('invalid_state', 'not a file');
    return item;
  }

  private progress(item: FileItem): void {
    this.emit({
      event: 'transfer_progress',
      item: item.id,
      state: item.state,
      bytes_done: item.bytes_done,
      total: item.size,
      path: item.path,
    });
    this.changed(item.id);
  }

  private stopTask(id: ItemId): Task | undefined {
    const t = this.tasks.get(id);
    if (t?.timer) clearTimeout(t.timer as ReturnType<typeof setTimeout>);
    if (t) t.timer = null;
    return t;
  }

  async download(id: ItemId): Promise<void> {
    this.ensureStarted();
    const item = this.file(id);
    if (item.is_mine || item.state === 'done' || item.state === 'local') {
      throw new BackendError('invalid_state', 'nothing to download');
    }
    if (this.tasks.get(id)?.timer) return;
    const author = authorOf(id);
    if (!this.members.has(author)) {
      item.state = 'source_unavailable';
      item.error_code = 'not_member';
      item.error = 'no member can serve the file';
      this.progress(item);
      return;
    }
    const task: Task = this.tasks.get(id) ?? { timer: null, consent: false };
    this.tasks.set(id, task);
    item.state = 'queued';
    item.path = 'offline';
    item.error = null;
    item.error_code = null;
    this.progress(item);
    task.timer = this.later(400, () => this.advance(id));
  }

  /** Moves a download on from wherever it stands, as the slow-link rules say. */
  private advance(id: ItemId): void {
    const item = this.items.get(id);
    const task = this.tasks.get(id);
    if (item?.kind !== 'file' || !task) return;
    task.timer = null;
    const peer = this.members.get(authorOf(id));
    if (!peer || peer.state === 'offline') {
      item.state = 'waiting_peer';
      item.path = 'offline';
      this.progress(item);
      return;
    }
    item.path = peer.state;
    if (item.size > this.relayCap()) {
      // The shared relay never carries it; a browser has no other path.
      item.state = 'waiting_direct';
      this.progress(item);
      return;
    }
    if (item.size > SLOW_ASK_ABOVE && !task.consent) {
      item.state = 'waiting_direct';
      this.progress(item);
      task.timer = this.later(1500, () => {
        task.timer = null;
        item.state = 'need_relay_confirm';
        this.progress(item);
        this.emit({ event: 'relay_confirm_needed', item: id, size: item.size, path: item.path });
      });
      return;
    }
    item.state = 'downloading';
    this.progress(item);
    const step = (): void => {
      const it = this.items.get(id);
      if (it?.kind !== 'file') return;
      const p = this.members.get(authorOf(id));
      if (!p || p.state === 'offline') {
        it.state = 'waiting_peer';
        it.path = 'offline';
        task.timer = null;
        this.progress(it);
        return;
      }
      // About 200 ms per event, with a little jitter like a real link.
      const rate = FAKE_RELAY_RATE * this.speed * (0.85 + Math.random() * 0.3);
      it.bytes_done = Math.min(it.size, Math.round(it.bytes_done + rate * 0.2));
      if (it.bytes_done >= it.size) {
        it.state = 'done';
        it.local_path = `files/received/${id.slice(0, 16)}/${it.name}`;
        it.internal = true;
        it.stored_at_ms = Date.now();
        it.done_path = it.path;
        task.timer = null;
        this.tasks.delete(id);
        this.progress(it);
        return;
      }
      this.emit({ event: 'transfer_progress', item: id, state: it.state, bytes_done: it.bytes_done, total: it.size, path: it.path });
      task.timer = this.later(200, step);
    };
    task.timer = this.later(200, step);
  }

  async cancel(id: ItemId): Promise<void> {
    const item = this.file(id);
    this.stopTask(id);
    this.tasks.delete(id);
    if (item.is_mine || item.state === 'done') return;
    item.state = 'remote';
    item.bytes_done = 0;
    item.path = 'offline';
    this.progress(item);
  }

  async confirmRelay(id: ItemId, allow: boolean): Promise<void> {
    const item = this.file(id);
    const task = this.tasks.get(id) ?? { timer: null, consent: false };
    this.tasks.set(id, task);
    this.stopTask(id);
    task.consent = allow;
    if (!allow || item.size > this.relayCap()) {
      item.state = 'waiting_direct';
      this.progress(item);
      return;
    }
    this.advance(id);
  }

  async delete(id: ItemId): Promise<void> {
    if (!this.items.has(id)) throw new BackendError('not_found', 'no such item');
    this.stopTask(id);
    this.tasks.delete(id);
    this.items.delete(id);
    this.blobs.delete(id);
    this.changed(id);
  }

  async deleteEverywhere(id: ItemId): Promise<void> {
    await this.delete(id);
  }

  // ------------------------------------------------------- stored files

  async openFile(id: ItemId): Promise<File> {
    this.ensureStarted();
    const item = this.file(id);
    if (item.state !== 'done' && item.state !== 'local') throw new BackendError('invalid_state', 'no bytes here');
    let blob = this.blobs.get(id);
    if (!blob) {
      blob = await fakeContent(item);
      this.blobs.set(id, blob);
    }
    const safeName = item.name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, '_') || 'file';
    return new File([blob], safeName, { type: item.mime });
  }

  async markExported(ids: ItemId[]): Promise<void> {
    const at = Date.now();
    for (const id of ids) {
      const item = this.items.get(id);
      if (!item) throw new BackendError('not_found', 'no such item');
      if (item.kind === 'file' && (item.state === 'done' || item.state === 'local')) {
        item.exported_at_ms = at;
        this.changed(id);
      }
    }
  }

  async deleteStored(ids: ItemId[]): Promise<CleanupReport> {
    const report: CleanupReport = { files: 0, bytes: 0, busy: 0, kept_for_peers: 0 };
    for (const id of ids) {
      const item = this.file(id);
      if (item.state !== 'done' && item.state !== 'local') continue;
      report.files++;
      report.bytes += item.size;
      this.blobs.delete(id);
      item.state = item.is_mine ? 'source_unavailable' : 'remote';
      item.bytes_done = 0;
      item.local_path = null;
      this.changed(id);
    }
    return report;
  }

  /** The core's rule, simplified: received files only (sent ones are kept for the other devices). */
  async cleanup(rule: CleanupRule, dryRun: boolean): Promise<CleanupReport> {
    const report: CleanupReport = { files: 0, bytes: 0, busy: 0, kept_for_peers: 0 };
    const now = Date.now();
    const matching: ItemId[] = [];
    for (const item of this.items.values()) {
      if (item.kind !== 'file') continue;
      if (item.state === 'local') {
        report.kept_for_peers++;
        continue;
      }
      if (item.state !== 'done') continue;
      const stored = item.stored_at_ms ?? item.timestamp_ms;
      if (rule.older_than !== null && now - stored < rule.older_than * 1000) continue;
      if (rule.exported_only && item.exported_at_ms === null) continue;
      matching.push(item.id);
      report.files++;
      report.bytes += item.size;
    }
    if (!dryRun) await this.deleteStored(matching);
    return report;
  }

  async storageUsage(): Promise<StorageUsage> {
    let received = 0;
    let receivedBytes = 0;
    let sent = 0;
    let sentBytes = 0;
    for (const i of this.items.values()) {
      if (i.kind !== 'file') continue;
      if (i.state === 'done') {
        received++;
        receivedBytes += i.size;
      } else if (i.state === 'local') {
        sent++;
        sentBytes += i.size;
      }
    }
    return {
      received_files: received,
      received_bytes: receivedBytes,
      sent_files: sent,
      sent_bytes: sentBytes,
      exported_files: 0,
      exported_bytes: 0,
      partial_bytes: 0,
      total_bytes: receivedBytes + sentBytes + 512 * KiB,
      volume_free: 6 * 1024 * MiB,
      volume_total: 8 * 1024 * MiB,
      over_limit: false,
      low_space: false,
    };
  }

  async settings(): Promise<Settings> {
    return clone(this.settingsValue);
  }

  async setSettings(settings: Settings): Promise<void> {
    this.settingsValue = clone(settings);
  }

  async plan(): Promise<Plan | null> {
    return this.planValue && this.planValue.expires_at_ms > Date.now() ? clone(this.planValue) : null;
  }

  async redeemCode(code: string): Promise<Plan> {
    this.ensureStarted();
    if (!code.trim()) throw new BackendError('invalid_code', 'empty code');
    await this.wait(800);
    if (!this.reachable) throw new BackendError('network', 'servers out of reach (fake)');
    // Codes containing this word fail, to show the error wording.
    if (code.toLowerCase().includes('invalid')) throw new BackendError('invalid_code', 'no such code');
    const from = Math.max(Date.now(), this.planValue?.expires_at_ms ?? 0);
    const plan: Plan = { expires_at_ms: from + PLAN_DAYS * 86_400_000, relay_file_cap: PLAN_RELAY_CAP };
    this.setPlan(plan);
    return clone(plan);
  }

  private setPlan(plan: Plan | null): void {
    this.planValue = clone(plan);
    this.emit({ event: 'plan_changed' });
    // Files that were over the cap may go on now.
    for (const [id, task] of this.tasks) if (task.timer === null) this.advance(id);
  }

  private relayCap(): number {
    return Math.max(RELAY_CAP, this.planValue?.relay_file_cap ?? 0);
  }

  events(): EventStream {
    return this.hub.subscribe();
  }

  // ----------------------------------------------------------- controls

  readonly controls: FakeControls = {
    setPlan: (plan) => this.setPlan(plan),
    others: () => [...this.members.values()].map((m) => ({
      id: m.id,
      name: m.name,
      platform: m.platform,
      relay_url: null,
      is_self: false,
      state: m.state,
      in_sync: m.state !== 'offline',
      rtt_ms: null,
    })),

    incomingText: (from, text, toAll = false) => {
      const sender = this.pickSender(from);
      if (!sender) return;
      const samples = [
        'Can you send me the slides from this morning?',
        'Here is the address: 12 Harbour Street, 3rd floor',
        '发票抬头：示例科技有限公司\n税号：91310000XXXXXXXXXX',
        'Remember to bring the charger.',
      ];
      this.receive(sender, toAll, (s) => ({
        kind: 'text',
        ...s,
        text: text ?? samples[Math.floor(Math.random() * samples.length)],
      }));
    },

    incomingFile: (size, name, from) => {
      const sender = this.pickSender(from);
      if (!sender) return;
      const fileName = name ?? (size > RELAY_CAP ? 'Holiday video.mov' : size > SLOW_ASK_ABOVE ? 'Site survey photos.zip' : 'Contract draft.pdf');
      const id = this.receive(sender, false, (s) => this.fileFields(s, fileName, size, null));
      this.autoDownload(id);
    },

    incomingPictures: (count, from) => {
      const sender = this.pickSender(from);
      if (!sender) return;
      const batch = count > 1 ? randomHex(32) : null;
      for (let i = 0; i < count; i++) {
        const id = this.receive(sender, false, (s) =>
          this.fileFields(s, `IMG_${3100 + i}.jpg`, Math.round((1.2 + Math.random()) * MiB), batch),
        );
        this.autoDownload(id);
      }
    },

    setPeerState: (device, state) => {
      const m = this.members.get(device);
      if (!m || m.state === state) return;
      m.state = state;
      this.emit({ event: 'peer_state', device, state });
      if (state === 'offline') return;
      for (const item of this.items.values()) {
        if (item.is_mine) {
          for (const d of item.deliveries) {
            if (d.device !== device || (d.state !== 'waiting' && d.state !== 'sent')) continue;
            if (item.kind === 'text') this.setDelivery(item.id, device, 'delivered');
            else if (item.size <= SLOW_ASK_ABOVE) this.simulateUpload(item.id, device);
          }
        } else if (item.kind === 'file' && item.state === 'waiting_peer' && authorOf(item.id) === device) {
          this.advance(item.id);
        }
      }
    },

    pairingRequest: () => {
      const request: PairingRequestInfo = {
        request_id: this.nextId++,
        device: randomHex(64),
        name: 'ThinkPad X1',
        platform: 'windows',
      };
      this.requests.push(request);
      this.emit({ event: 'pairing_request', ...request });
    },

    qrScanned: () => {
      if (this.lastQr) this.tickets.delete(this.lastQr);
      this.emit({ event: 'ticket_spent', kind: 'qr' });
      this.later(900, () => this.join({ name: 'iPhone 16', platform: 'ios' }));
    },

    removedFromCircle: () => {
      for (const id of [...this.members.keys()]) this.dropMember(id);
      this.emit({ event: 'error', code: 'removed_from_circle', message: 'removed by another member', item: null, device: null });
      this.emit({ event: 'circle_changed' });
    },

    setServiceReachable: (reachable) => {
      if (reachable === this.reachable) return;
      this.reachable = reachable;
      if (!reachable) {
        for (const m of this.members.values()) {
          this.statesBeforeOutage.set(m.id, m.state);
          this.controls.setPeerState(m.id, 'offline');
        }
      } else {
        for (const [id, state] of this.statesBeforeOutage) this.controls.setPeerState(id, state);
        this.statesBeforeOutage.clear();
      }
    },

    serviceReachable: () => this.reachable,

    backgroundError: (code) => {
      this.emit({ event: 'error', code, message: `fake ${code}`, item: null, device: null });
    },
  };

  private pickSender(from?: DeviceId): FakeMember | null {
    if (from) return this.members.get(from) ?? null;
    const online = [...this.members.values()].filter((m) => m.state !== 'offline');
    return online[0] ?? [...this.members.values()][0] ?? null;
  }

  private receive(
    sender: FakeMember,
    toAll: boolean,
    make: (s: Omit<TextItem, 'kind' | 'text'>) => TimelineItem,
  ): ItemId {
    const self = this.self!;
    const s = this.stamp(sender.id);
    const to = toAll ? [...this.members.keys(), self.id].filter((d) => d !== sender.id) : [self.id];
    const item = make({
      id: s.id,
      timestamp_ms: s.ms,
      hlc: s.hlc,
      author_name: sender.name,
      is_mine: false,
      to_all: toAll,
      recipients: to.map((d) => this.recipient(d)),
      deliveries: [],
    });
    this.items.set(item.id, item);
    this.changed(item.id);
    return item.id;
  }

  private fileFields(base: Omit<TextItem, 'kind' | 'text'>, name: string, size: number, batch: string | null): FileItem {
    return {
      ...base,
      kind: 'file',
      name,
      size,
      mime: mimeOf(name),
      batch_id: batch,
      rel_path: null,
      state: 'remote',
      bytes_done: 0,
      local_path: null,
      internal: false,
      stored_at_ms: null,
      exported_at_ms: null,
      error: null,
      error_code: null,
      path: 'offline',
      done_path: null,
    };
  }

  private autoDownload(id: ItemId): void {
    const item = this.items.get(id);
    const limit = this.settingsValue.auto_download_limit;
    if (item?.kind === 'file' && (limit === null || item.size <= limit)) void this.download(id);
  }
}

/** Bytes for a file the fake "holds": a drawn picture, or some text. */
async function fakeContent(item: FileItem): Promise<Blob> {
  const ext = item.name.slice(item.name.lastIndexOf('.') + 1).toLowerCase();
  if (['jpg', 'jpeg', 'png', 'webp'].includes(ext) && typeof OffscreenCanvas !== 'undefined') {
    const canvas = new OffscreenCanvas(960, 720);
    const g = canvas.getContext('2d');
    if (g) {
      let seed = 0;
      for (const ch of item.id) seed = (seed * 31 + ch.charCodeAt(0)) >>> 0;
      const hue = seed % 360;
      const sky = g.createLinearGradient(0, 0, 0, 720);
      sky.addColorStop(0, `hsl(${hue} 55% 72%)`);
      sky.addColorStop(1, `hsl(${(hue + 40) % 360} 45% 38%)`);
      g.fillStyle = sky;
      g.fillRect(0, 0, 960, 720);
      g.fillStyle = `hsl(${(hue + 180) % 360} 30% 22% / 0.85)`;
      g.beginPath();
      g.moveTo(0, 720);
      for (let x = 0; x <= 960; x += 60) g.lineTo(x, 470 + Math.sin(x / 90 + seed) * 60);
      g.lineTo(960, 720);
      g.fill();
      g.fillStyle = 'rgb(255 255 255 / 0.9)';
      g.beginPath();
      g.arc(700, 180, 54, 0, Math.PI * 2);
      g.fill();
      return canvas.convertToBlob({ type: ext === 'png' ? 'image/png' : 'image/jpeg', quality: 0.85 });
    }
  }
  return new Blob([`FerryBeam development data for ${item.name}\n`], { type: 'text/plain' });
}
