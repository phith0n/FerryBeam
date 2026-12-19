// Small helpers over the backend's model types. No I/O.

import type { ConnState, DeviceId, FileItem, ItemId, Scope, SendTo, TimelineItem } from './backend';

export const EVERYTHING: Scope = { kind: 'everything' };
export const ALL_DEVICES: Scope = { kind: 'all' };
export const withDevice = (device: DeviceId): Scope => ({ kind: 'with', device });

/** A stable string for a scope (map keys, element keys). */
export function scopeKey(scope: Scope): string {
  return scope.kind === 'with' ? `with:${scope.device}` : scope.kind;
}

export function sameScope(a: Scope | null | undefined, b: Scope | null | undefined): boolean {
  if (!a || !b) return a === b;
  return scopeKey(a) === scopeKey(b);
}

export function scopeDevice(scope: Scope): DeviceId | null {
  return scope.kind === 'with' ? scope.device : null;
}

/** The author and the exact stamp of an item id. */
export function parseItemId(id: ItemId): { author: DeviceId; stamp: bigint } {
  const cut = id.indexOf(':');
  return { author: id.slice(0, cut), stamp: BigInt(id.slice(cut + 1)) };
}

export function authorOf(id: ItemId): DeviceId {
  return id.slice(0, id.indexOf(':'));
}

/** Timeline order, oldest first: by stamp, then author (as the core sorts). */
export function compareItemIds(a: ItemId, b: ItemId): number {
  const x = parseItemId(a);
  const y = parseItemId(b);
  if (x.stamp !== y.stamp) return x.stamp < y.stamp ? -1 : 1;
  return x.author < y.author ? -1 : x.author > y.author ? 1 : 0;
}

/** Whether [item] belongs to the conversation [scope] (as `Node::timeline` decides). */
export function scopeIncludes(scope: Scope, item: TimelineItem, self: DeviceId | null): boolean {
  switch (scope.kind) {
    case 'everything':
      return true;
    case 'all':
      return item.to_all;
    case 'with': {
      if (item.to_all) return false;
      const author = authorOf(item.id);
      if (author === scope.device) return true;
      return author === self && item.recipients.some((r) => r.device === scope.device);
    }
  }
}

export function isSlow(state: ConnState): boolean {
  return state === 'relay' || state === 'bluetooth';
}

export function isFile(item: TimelineItem): item is FileItem {
  return item.kind === 'file';
}

/** The recipients other than this device. */
export function otherRecipients(item: TimelineItem) {
  return item.recipients.filter((r) => !r.is_self);
}

export function sendToAll(): SendTo {
  return { kind: 'all' };
}

export function sendToDevice(device: DeviceId): SendTo {
  return { kind: 'devices', devices: [device] };
}

/** Bytes still missing locally of a file in a download state. */
export function isDownloading(item: FileItem): boolean {
  return (
    item.state === 'queued' ||
    item.state === 'downloading' ||
    item.state === 'waiting_direct' ||
    item.state === 'need_relay_confirm' ||
    item.state === 'waiting_peer'
  );
}
