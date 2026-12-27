import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { DeviceId, FileItem, FileState, SendTo, TimelineItem } from '../backend/backend';
import { FakeBackend } from '../backend/fake';
import { t } from '../i18n';
import { AppStore } from '../state/store';
import { entryActions, pictureGroupActions } from './Entry';
import { ask, choose, toast } from './overlays';

vi.mock('./overlays', async (original) => ({
  ...(await original<typeof import('./overlays')>()),
  ask: vi.fn(),
  choose: vi.fn(),
  toast: vi.fn(),
}));

/** The fake's three devices, and what was handed to the backend for sending. */
async function started() {
  const fake = new FakeBackend({ scenario: 'paired', timeScale: 0 });
  const store = new AppStore(fake, { serviceCheckMs: 1e9 });
  await store.init({ device_name: 'Test browser' });
  const sendText = vi.spyOn(fake, 'sendText').mockResolvedValue('');
  const forwardFiles = vi.spyOn(fake, 'forwardFiles').mockResolvedValue([]);
  return { store, sendText, forwardFiles, ids: store.others.map((m) => m.id) };
}

/** A message from `author` to this device and `also`. */
function message(store: AppStore, author: DeviceId, also: DeviceId[], file?: { state: FileState; size?: number }): TimelineItem {
  const base = {
    id: `${author}:1`,
    is_mine: store.isSelf(author),
    recipients: [store.self!.id, ...also].map((device) => ({ device, name: '', platform: null, is_self: store.isSelf(device) })),
    deliveries: [],
  };
  return (
    file ? { ...base, kind: 'file', name: 'a.pdf', size: 1000, ...file } : { ...base, kind: 'text', text: 'hello' }
  ) as unknown as TimelineItem;
}

const action = (store: AppStore, item: TimelineItem) => entryActions(store, item).find((a) => a.id === 'forward');

beforeEach(() => {
  vi.mocked(ask).mockReset();
  vi.mocked(choose).mockReset();
  vi.mocked(toast).mockReset();
});

describe('Forward', () => {
  it('is offered only while a device is left that is no party to the message', async () => {
    const { store, ids } = await started();
    expect(ids).toHaveLength(3);
    expect(action(store, message(store, ids[0], [ids[1]]))).toBeDefined();
    expect(action(store, message(store, ids[0], [ids[1], ids[2]]))).toBeUndefined();
    expect(action(store, message(store, store.self!.id, [ids[0]]))).toBeDefined();
    expect(action(store, message(store, store.self!.id, ids))).toBeUndefined();
  });

  it('is offered for a file only when all of it is here', async () => {
    const { store, ids } = await started();
    const offered = (state: FileState): boolean => action(store, message(store, ids[0], [], { state })) !== undefined;
    expect((['done', 'local'] as const).map(offered)).toEqual([true, true]);
    expect((['remote', 'downloading', 'failed', 'source_unavailable'] as const).map(offered)).toEqual([false, false, false, false]);
  });

  it('asks before sending a text to the one device left', async () => {
    const { store, ids, sendText } = await started();
    const item = message(store, ids[0], [ids[1]]);
    vi.mocked(ask).mockResolvedValueOnce(false);
    action(store, item)!.run();
    await vi.waitFor(() => expect(ask).toHaveBeenCalledTimes(1));
    vi.mocked(ask).mockResolvedValueOnce(true);
    action(store, item)!.run();
    await vi.waitFor(() => expect(toast).toHaveBeenCalled());
    expect(sendText.mock.calls).toEqual([['hello', { kind: 'devices', devices: [ids[2]] }]]);
  });

  it('sends a file to the device picked, or to every device that does not have it', async () => {
    const { store, ids, forwardFiles } = await started();
    const item = message(store, ids[0], [], { state: 'done' });
    const targets: SendTo[] = [];
    // The conversation list's order, whatever it is.
    store.conversations.reverse();
    const nameOf = (id: DeviceId): string => store.member(id)!.name;
    const offered = store.conversations.map((c) => c.name || t.allDevices).filter((name) => name !== nameOf(ids[0]));
    for (const pick of [t.allDevices, nameOf(ids[2])]) {
      vi.mocked(choose).mockImplementationOnce(async ({ choices }) => {
        expect(choices.map((c) => c.label)).toEqual(offered);
        return offered.indexOf(pick);
      });
      action(store, item)!.run();
      await vi.waitFor(() => expect(forwardFiles).toHaveBeenCalledTimes(targets.length + 1));
      expect(forwardFiles.mock.lastCall![0]).toEqual([item.id]);
      targets.push(forwardFiles.mock.lastCall![1]);
    }
    // "All devices" leaves out the author, which has the file.
    expect(targets).toEqual([
      { kind: 'devices', devices: [ids[1], ids[2]] },
      { kind: 'devices', devices: [ids[2]] },
    ]);
    // The author has left since: those that remain are all devices.
    await store.forward([message(store, 'f'.repeat(64), [], { state: 'done' })], ids);
    expect(forwardFiles.mock.lastCall![1]).toEqual({ kind: 'all' });
  });

  it('sends the pictures of a grid in one call, once all of them are here', async () => {
    const { store, ids, forwardFiles } = await started();
    const picture = (n: number, also: DeviceId[], state: FileState): FileItem =>
      ({ ...message(store, ids[0], also, { state }), id: `${ids[0]}:${n}` }) as FileItem;
    const grid = (items: FileItem[]) => pictureGroupActions(store, items).find((a) => a.id === 'forward');
    expect(grid([picture(1, [], 'done'), picture(2, [], 'downloading')])).toBeUndefined();
    // Between them the pictures went to every device.
    expect(grid([picture(1, [ids[1]], 'done'), picture(2, [ids[2]], 'done')])).toBeUndefined();

    vi.mocked(ask).mockResolvedValueOnce(true);
    const items = [picture(1, [ids[1]], 'done'), picture(2, [], 'done')];
    grid(items)!.run();
    await vi.waitFor(() => expect(toast).toHaveBeenCalled());
    expect(forwardFiles.mock.calls).toEqual([[items.map((i) => i.id), { kind: 'devices', devices: [ids[2]] }]]);
  });

  it('refuses a file that is too large for the web version', async () => {
    const { store, ids, forwardFiles } = await started();
    const item = message(store, ids[0], [], { state: 'done', size: 101 << 20 }) as FileItem;
    action(store, item)!.run();
    await vi.waitFor(() => expect(toast).toHaveBeenCalledTimes(1));
    expect(vi.mocked(toast).mock.calls[0][0]).toContain('a.pdf');
    expect(choose).not.toHaveBeenCalled();
    expect(forwardFiles).not.toHaveBeenCalled();

    // With Plus the same file may go.
    await store.redeemCode('ABCD-EFGH');
    vi.mocked(choose).mockResolvedValueOnce(null);
    action(store, item)!.run();
    await vi.waitFor(() => expect(choose).toHaveBeenCalledTimes(1));
    expect(toast).toHaveBeenCalledTimes(1);
  });
});
