// Getting at the bytes of files this device holds: pictures shown in the
// page and files saved as browser downloads. Nothing received is ever shown
// as a document: pictures are decoded as the image type their name says
// (never SVG or HTML), everything else is only saved.

import type { FileItem, ItemId } from '../backend/backend';
import { imageType, safeDownloadName } from '../format';
import type { AppStore } from '../state/store';

const MAX_CACHED = 80;
const pictures = new Map<string, Promise<string>>();

function key(item: FileItem): string {
  return `${item.id}|${item.state}`;
}

/** An object URL for a picture, typed by its name. Rejects for anything else. */
export function pictureUrl(store: AppStore, item: FileItem): Promise<string> {
  const k = key(item);
  const cached = pictures.get(k);
  if (cached) {
    pictures.delete(k);
    pictures.set(k, cached); // most recently used last
    return cached;
  }
  const type = imageType(item.name);
  if (!type) return Promise.reject(new Error('not a picture'));
  const made = store.openFile(item.id).then((file) => URL.createObjectURL(new Blob([file], { type })));
  made.catch(() => pictures.delete(k));
  pictures.set(k, made);
  while (pictures.size > MAX_CACHED) {
    const [oldest, url] = pictures.entries().next().value as [string, Promise<string>];
    pictures.delete(oldest);
    void url.then((u) => URL.revokeObjectURL(u)).catch(() => {});
  }
  return made;
}

/** Drops cached pictures of an item (deleted, or its copy removed). */
export function forgetPictures(id: ItemId): void {
  for (const [k, url] of pictures) {
    if (k.startsWith(`${id}|`)) {
      pictures.delete(k);
      void url.then((u) => URL.revokeObjectURL(u)).catch(() => {});
    }
  }
}

/**
 * Saves a file the browser's way (a download), then records the export.
 * The bytes go out as `application/octet-stream` so the browser stores them
 * rather than opening them.
 */
export async function saveFile(store: AppStore, item: FileItem): Promise<void> {
  const file = await store.openFile(item.id);
  const url = URL.createObjectURL(new Blob([file], { type: 'application/octet-stream' }));
  const a = document.createElement('a');
  a.href = url;
  a.download = safeDownloadName(file.name || item.name);
  a.rel = 'noopener';
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
  await store.markExported([item.id]);
}
