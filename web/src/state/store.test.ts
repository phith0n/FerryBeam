import { describe, expect, it } from 'vitest';
import type { Settings, TimelineItem } from '../backend/backend';
import { FakeBackend } from '../backend/fake';
import { ALL_DEVICES, EVERYTHING, compareItemIds, sameScope, withDevice } from '../backend/model';
import {
  AppStore,
  autoDownloadOn,
  autoDownloadUpTo,
  merged,
  sameDeviceName,
  withAutoDownload,
  type Notice,
} from './store';

const MiB = 1024 * 1024;

async function until(check: () => boolean, ms = 3000): Promise<void> {
  const end = Date.now() + ms;
  while (!check()) {
    if (Date.now() > end) throw new Error('condition not reached');
    await new Promise((r) => setTimeout(r, 2));
  }
}

async function started(scenario: 'paired' | 'fresh' = 'paired') {
  const fake = new FakeBackend({ scenario, timeScale: 0 });
  // Checks run only when a test calls checkService (no timer in tests).
  const store = new AppStore(fake, { serviceCheckMs: 1e9 });
  const notices: Notice[] = [];
  store.onNotice((n) => notices.push(n));
  await store.init({ device_name: 'Test browser' });
  return { fake, store, notices };
}

describe('AppStore', () => {
  it('shows first run until a pairing, then one conversation', async () => {
    const { store, notices } = await started('fresh');
    expect(store.firstRun).toBe(true);
    expect(store.targetFor(EVERYTHING)).toBeNull();
    await store.pair('ferrybeam:pair:AAAAbbbbCCCCddddEEEEffffGGGGhhhhIIII');
    await until(() => store.others.length === 1);
    expect(notices.some((n) => n.kind === 'paired')).toBe(true);
    expect(store.firstRun).toBe(false);
    expect(store.listMode).toBe(false);
    expect(store.shownScope).toEqual(EVERYTHING);
    expect(store.targetFor(EVERYTHING)).toEqual({ kind: 'devices', devices: [store.others[0].id] });
  });

  it('counts arrivals in a conversation that is not open as unread', async () => {
    const { store, fake, notices } = await started();
    await store.openConversation(ALL_DEVICES);
    const phone = store.others.find((m) => m.name === 'Pixel 8')!;
    fake.controls.incomingText(phone.id, 'one');
    fake.controls.incomingText(phone.id, 'two');
    await until(() => store.unreadOf(withDevice(phone.id)) === 2);
    expect(notices.filter((n) => n.kind === 'incoming').length).toBeGreaterThan(0);
    await store.openConversation(withDevice(phone.id));
    expect(store.unreadOf(withDevice(phone.id))).toBe(0);
    expect(store.openItems.at(-1)).toMatchObject({ kind: 'text', text: 'two' });
  });

  it('keeps the conversation of a removed device read-only', async () => {
    const { store } = await started();
    const phone = store.others.find((m) => m.name === 'Pixel 8')!;
    expect(store.targetFor(withDevice(phone.id))).toEqual({ kind: 'devices', devices: [phone.id] });
    await store.removeMember(phone.id);
    expect(store.targetFor(withDevice(phone.id))).toBeNull();
    expect(store.conversations.at(-1)).toMatchObject({ scope: withDevice(phone.id), is_member: false });
  });

  it('lists a device that joins, in the order the backend gives', async () => {
    const { store, fake } = await started();
    expect(store.conversations).toHaveLength(4);
    fake.controls.pairingRequest();
    await until(() => store.pairingRequests.length === 1);
    await store.respondPairing(store.pairingRequests[0], true);
    await until(() => store.conversations.length === 5);
    expect(store.conversations).toEqual(await fake.conversations());
  });

  it('pins a conversation to the top and unpins it', async () => {
    const { store } = await started();
    const before = store.conversations.map((c) => c.scope);
    const last = before.at(-1)!;
    await store.setPinned(last, true);
    expect(store.conversations.map((c) => c.scope)).toEqual([last, ...before.slice(0, -1)]);
    expect(store.conversations.map((c) => c.pinned)).toEqual([true, false, false, false]);
    await store.setPinned(last, false);
    expect(store.conversations.map((c) => c.scope)).toEqual(before);
  });

  it('deletes a conversation; only one with a removed device leaves the list', async () => {
    const { store, fake } = await started();
    const phone = store.others.find((m) => m.name === 'Pixel 8')!;
    const mac = store.others.find((m) => m.name === 'MacBook Air')!;
    const row = (id: string) => store.conversations.find((c) => sameScope(c.scope, withDevice(id)));
    await store.openConversation(withDevice(phone.id));
    fake.controls.incomingText(mac.id, 'one');
    await until(() => store.unreadOf(withDevice(mac.id)) === 1);

    await store.deleteConversation(withDevice(mac.id));
    expect(row(mac.id)).toMatchObject({ last: null });
    expect(store.unreadOf(withDevice(mac.id))).toBe(0);

    await store.deleteConversation(withDevice(phone.id));
    await store.settled();
    expect(row(phone.id)).toMatchObject({ last: null });
    expect(store.openScope).toEqual(withDevice(phone.id));
    expect(store.openItems).toHaveLength(0);

    fake.controls.incomingText(phone.id, 'two');
    await until(() => store.openItems.length === 1);
    await store.removeMember(phone.id);
    await store.deleteConversation(withDevice(phone.id));
    expect(row(phone.id)).toBeUndefined();
    expect(store.openScope).toBeNull();
  });

  it('answers a join request once', async () => {
    const { store, fake } = await started();
    fake.controls.pairingRequest();
    await until(() => store.pairingRequests.length === 1);
    await store.respondPairing(store.pairingRequests[0], true);
    expect(store.pairingRequests).toHaveLength(0);
    await until(() => store.others.length === 4);
  });

  it('shows the banner when another device removed this one', async () => {
    const { store, fake } = await started();
    fake.controls.removedFromCircle();
    await until(() => store.removedAlert && store.others.length === 0);
    expect(store.firstRun).toBe(false); // the history is still here
    store.dismissRemovedAlert();
    expect(store.removedAlert).toBe(false);
  });

  it('resets to a new device', async () => {
    const { store } = await started();
    const before = store.self!.id;
    await store.resetDevice({ device_name: 'Again' });
    expect(store.phase).toBe('ready');
    expect(store.self!.id).not.toBe(before);
    expect(store.others).toHaveLength(0);
    expect(store.firstRun).toBe(true);
  });

  it('reports another tab as data_dir_locked', async () => {
    const store = new AppStore(new FakeBackend({ scenario: 'locked', timeScale: 0 }));
    await store.init({ device_name: 'x' });
    expect(store.phase).toBe('failed');
    expect(store.startError?.code).toBe('data_dir_locked');
  });
});

describe('cannot reach the service', () => {
  it('says so only after 10 s without a break, and clears by itself', async () => {
    const { store, fake } = await started();
    await store.checkService(0);
    expect(store.serviceDown).toBe(false);

    fake.controls.setServiceReachable(false);
    await store.checkService(1_000);
    await store.checkService(6_000);
    await store.checkService(10_999);
    expect(store.serviceDown).toBe(false);
    await store.checkService(11_000);
    expect(store.serviceDown).toBe(true);

    fake.controls.setServiceReachable(true);
    await store.checkService(13_000);
    expect(store.serviceDown).toBe(false);
  });

  it('stays quiet through brief reconnects', async () => {
    const { store, fake } = await started();
    fake.controls.setServiceReachable(false);
    await store.checkService(0);
    await store.checkService(8_000);
    fake.controls.setServiceReachable(true);
    await store.checkService(9_000); // back for a moment: the run starts over
    fake.controls.setServiceReachable(false);
    await store.checkService(10_000);
    await store.checkService(19_000);
    expect(store.serviceDown).toBe(false);
    await store.checkService(20_000);
    expect(store.serviceDown).toBe(true);
  });
});

describe('merged', () => {
  const a = 'aa'.repeat(32);
  const b = 'bb'.repeat(32);
  const item = (author: string, stamp: bigint, text = 't'): TimelineItem => ({
    kind: 'text',
    id: `${author}:${stamp}`,
    timestamp_ms: Number(stamp >> 16n),
    hlc: Number(stamp),
    author_name: '',
    is_mine: false,
    to_all: true,
    recipients: [],
    deliveries: [],
    text,
  });

  it('inserts in timeline order, replaces, and removes', () => {
    const x = item(a, 100n);
    const z = item(a, 300n);
    const y = item(b, 200n);
    let list = merged([x, z], y.id, y, ALL_DEVICES, false, null);
    expect(list.map((i) => i.id)).toEqual([x.id, y.id, z.id]);
    list = merged(list, y.id, { ...y, text: 'edited' } as TimelineItem, ALL_DEVICES, false, null);
    expect(list[1]).toMatchObject({ text: 'edited' });
    list = merged(list, y.id, null, ALL_DEVICES, false, null);
    expect(list.map((i) => i.id)).toEqual([x.id, z.id]);
  });

  it('leaves out an item older than a page with more before it', () => {
    const x = item(a, 100n);
    const old = item(b, 50n);
    expect(merged([x], old.id, old, ALL_DEVICES, true, null)).toEqual([x]);
  });

  it('drops an item that does not belong to the scope', () => {
    const direct = { ...item(a, 100n), to_all: false } as TimelineItem;
    expect(merged([], direct.id, direct, ALL_DEVICES, false, null)).toEqual([]);
  });
});

describe('compareItemIds', () => {
  it('orders by the exact stamp beyond 2^53, then by author', () => {
    const a = 'aa'.repeat(32);
    const b = 'bb'.repeat(32);
    const s1 = 117632523434721280n;
    const s2 = 117632523434721281n; // same as s1 as a JS number
    expect(Number(s1)).toBe(Number(s2));
    expect(compareItemIds(`${b}:${s1}`, `${a}:${s2}`)).toBeLessThan(0);
    expect(compareItemIds(`${a}:${s1}`, `${b}:${s1}`)).toBeLessThan(0);
  });
});

describe('settings', () => {
  it('compares names as a person would, with the other devices but not this one’s own', async () => {
    for (const [a, b, same] of [
      ['Home PC', 'home pc', true],
      ['Pixel 8', '  pixel 8 ', true],
      // Names are shown without direction controls, so they are compared without them.
      ['Pixel 8', '‮Pixel 8', true],
      ['Café', 'Café', true],
      ['Home PC', 'Home PC 2', false],
      ['', '', false],
      ['   ', '   ', false],
    ] as const) {
      expect(sameDeviceName(a, b), `${a} / ${b}`).toBe(same);
    }
    const { store } = await started();
    expect(store.nameUsedByOther('Pixel 8')).toBe(true);
    expect(store.nameUsedByOther('Pixel 9')).toBe(false);
    expect(store.nameUsedByOther('Test browser')).toBe(false);
  });

  it('says up to which size files come by themselves in a browser', () => {
    const base: Settings = {
      relay_policy: 'default',
      slow_files: 10 * MiB,
      auto_download_limit: 20 * MiB,
      relay: { mode: 'official' },
      server_url: null,
    };
    // Larger files wait for the user on the relay anyway.
    expect(autoDownloadUpTo(base)).toBe(10 * MiB);
    expect(autoDownloadUpTo({ ...base, auto_download_limit: 5 * MiB })).toBe(5 * MiB);
    expect(autoDownloadUpTo({ ...base, auto_download_limit: null, slow_files: 'unlimited' })).toBe(100 * MiB);
    expect(autoDownloadOn({ ...base, auto_download_limit: 0 })).toBe(false);
    expect(withAutoDownload({ ...base, auto_download_limit: 0 }, true).auto_download_limit).toBe(20 * MiB);
    expect(withAutoDownload(base, false)).toEqual({ ...base, auto_download_limit: 0 });
  });
});
