import { describe, expect, it } from 'vitest';
import type { Settings, TimelineItem } from '../backend/backend';
import { FakeBackend } from '../backend/fake';
import { ALL_DEVICES, EVERYTHING, compareItemIds, withDevice } from '../backend/model';
import {
  AppStore,
  WEB_AUTO_DOWNLOAD_LIMIT,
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

async function started(scenario: 'paired' | 'fresh' = 'paired', speed = 1) {
  const fake = new FakeBackend({ scenario, timeScale: 0, speed });
  // Checks run only when a test calls checkService (no timer in tests).
  const store = new AppStore(fake, { serviceCheckMs: 1e9 });
  const notices: Notice[] = [];
  store.onNotice((n) => notices.push(n));
  await store.init({ device_name: 'Test browser' });
  return { fake, store, notices };
}

describe('AppStore', () => {
  it('starts with the devices and conversations of a paired device', async () => {
    const { store } = await started();
    expect(store.phase).toBe('ready');
    expect(store.self?.name).toBe('Test browser');
    expect(store.self?.platform).toBe('web');
    expect(store.others).toHaveLength(3);
    expect(store.listMode).toBe(true);
    expect(store.firstRun).toBe(false);
    const rows = store.conversationRows();
    expect(rows[0].scope).toEqual(ALL_DEVICES);
    expect(rows).toHaveLength(4);
  });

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

  it('refuses something that is not a pairing code', async () => {
    const { store } = await started('fresh');
    await expect(store.pair('hello')).rejects.toMatchObject({ code: 'invalid_ticket' });
    expect(store.pairing).toBeNull();
  });

  it('sends a text and follows its delivery', async () => {
    const { store } = await started('fresh');
    await store.pair('ferrybeam:pair:AAAAbbbbCCCCddddEEEEffffGGGGhhhhIIII');
    await until(() => store.others.length === 1);
    await store.sendText('hello', EVERYTHING);
    await until(() => store.openItems.some((i) => i.kind === 'text' && i.text === 'hello'));
    await until(() => store.openItems[0]?.deliveries[0]?.state === 'delivered');
    expect(store.openItems[0].is_mine).toBe(true);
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

  it('asks before a large file and holds one too large for the web', async () => {
    const { store, fake } = await started('paired', 50);
    const phone = store.others.find((m) => m.name === 'Pixel 8')!;
    await store.openConversation(withDevice(phone.id));
    fake.controls.incomingFile(40 * MiB, 'big.zip', phone.id);
    fake.controls.incomingFile(300 * MiB, 'huge.mov', phone.id);
    const file = (name: string) =>
      store.openItems.find((i): i is Extract<TimelineItem, { kind: 'file' }> => i.kind === 'file' && i.name === name);
    await until(() => file('big.zip')?.state === 'remote' && file('huge.mov')?.state === 'remote');

    await store.download(file('big.zip')!.id);
    await until(() => file('big.zip')?.state === 'need_relay_confirm');
    await store.confirmRelay(file('big.zip')!.id, true);
    await until(() => file('big.zip')?.state === 'downloading');
    await store.cancel(file('big.zip')!.id);
    await until(() => file('big.zip')?.state === 'remote');

    await store.download(file('huge.mov')!.id);
    await until(() => file('huge.mov')?.state === 'waiting_direct');
  });

  it('downloads a small file to the end and reports it', async () => {
    const { store, fake, notices } = await started('paired', 200);
    const phone = store.others.find((m) => m.name === 'Pixel 8')!;
    await store.openConversation(withDevice(phone.id));
    fake.controls.incomingFile(2 * MiB, 'small.pdf', phone.id);
    await until(() => notices.some((n) => n.kind === 'downloaded'));
    const done = store.openItems.find((i) => i.kind === 'file' && i.name === 'small.pdf');
    expect(done).toMatchObject({ state: 'done', bytes_done: 2 * MiB });
    const file = await store.openFile(done!.id);
    expect(file.name).toBe('small.pdf');
  });

  it('keeps the conversation of a removed device read-only', async () => {
    const { store } = await started();
    const phone = store.others.find((m) => m.name === 'Pixel 8')!;
    expect(store.targetFor(withDevice(phone.id))).toEqual({ kind: 'devices', devices: [phone.id] });
    await store.removeMember(phone.id);
    expect(store.targetFor(withDevice(phone.id))).toBeNull();
    const left = store.conversationRows().find((c) => c.scope.kind === 'with' && c.scope.device === phone.id);
    expect(left?.is_member).toBe(false);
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

  it('takes the devices offline in the fake and brings them back', async () => {
    const { store, fake } = await started();
    const online = store.others.filter((m) => m.state !== 'offline').length;
    fake.controls.setServiceReachable(false);
    await until(() => store.others.every((m) => m.state === 'offline'));
    fake.controls.setServiceReachable(true);
    await until(() => store.others.filter((m) => m.state !== 'offline').length === online);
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
  it('recognises a name another device already has, but not this device’s own', async () => {
    const { store } = await started();
    expect(store.nameUsedByOther('Pixel 8')).toBe(true);
    expect(store.nameUsedByOther('  pixel 8 ')).toBe(true);
    // Names are shown without direction controls, so they are compared without them.
    expect(store.nameUsedByOther('‮Pixel 8')).toBe(true);
    expect(store.nameUsedByOther('Pixel 9')).toBe(false);
    expect(store.nameUsedByOther('Test browser')).toBe(false);
    expect(store.nameUsedByOther('   ')).toBe(false);
  });

  it('compares names as a person would', () => {
    expect(sameDeviceName('Home PC', 'home pc')).toBe(true);
    expect(sameDeviceName('Café', 'Café')).toBe(true);
    expect(sameDeviceName('Home PC', 'Home PC 2')).toBe(false);
    expect(sameDeviceName('', '')).toBe(false);
  });

  it('turns automatic downloads off and back on to the browser default', async () => {
    const { store, fake } = await started();
    await store.loadSettings();
    expect(store.settings?.auto_download_limit).toBe(WEB_AUTO_DOWNLOAD_LIMIT);
    expect(autoDownloadOn(store.settings!)).toBe(true);
    await store.setAutoDownload(false);
    expect((await fake.settings()).auto_download_limit).toBe(0);
    expect(autoDownloadOn(store.settings!)).toBe(false);
    await store.setAutoDownload(true);
    expect((await fake.settings()).auto_download_limit).toBe(WEB_AUTO_DOWNLOAD_LIMIT);
    // Everything else is left as it was.
    expect(await fake.settings()).toEqual(store.settings);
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

  it('counts a clean-up first, then deletes only when asked', async () => {
    const { store, fake } = await started();
    await store.refreshStorage();
    expect(store.storage?.received_files).toBeGreaterThan(0);
    const received = (await fake.timeline(EVERYTHING, null, 500)).find(
      (i) => i.kind === 'file' && i.state === 'done' && !i.is_mine,
    )!;
    const saved = { older_than: null, exported_only: true };
    expect(await store.cleanup(saved, true)).toMatchObject({ files: 0 });
    await store.markExported([received.id]);
    const preview = await store.cleanup(saved, true);
    expect(preview.files).toBe(1);
    expect(await fake.item(received.id)).toMatchObject({ state: 'done' });
    const before = store.storage!.received_files;
    const done = await store.cleanup(saved, false);
    expect(done).toMatchObject({ files: 1, bytes: preview.bytes });
    expect(await fake.item(received.id)).toMatchObject({ state: 'remote' });
    expect(store.storage!.received_files).toBe(before - 1);
  });
});
