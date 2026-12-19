// Getting at the bytes of files this device holds: pictures shown in the
// page, PDFs opened in the browser's own reader, and files saved as browser
// downloads. The page itself never shows a received file as a document:
// pictures are decoded as the image type their name says (never SVG or
// HTML), a PDF goes to a tab of its own as `application/pdf` and nothing
// else, everything else is only saved.

import type { FileItem, ItemId } from '../backend/backend';
import { imageType, isKeptPdf, safeDownloadName } from '../format';
import type { AppStore } from '../state/store';

const MAX_CACHED = 80;
const pictures = new Map<string, Promise<string>>();

function key(item: FileItem): string {
  return `${item.id}|${item.state}`;
}

/** An object URL for a picture, typed by its name. Rejects for anything else. */
export function pictureUrl(store: AppStore, item: FileItem): Promise<string> {
  const type = imageType(item.name);
  if (!type) return Promise.reject(new Error('not a picture'));
  return typedUrl(store, item, type);
}

/**
 * An object URL for a PDF, to open in a tab of its own. The type is fixed,
 * so whatever the file really holds, the browser hands it to its PDF reader
 * and never runs it as a page. Rejects for anything not named `.pdf`.
 */
export function pdfUrl(store: AppStore, item: FileItem): Promise<string> {
  if (!isKeptPdf(item)) return Promise.reject(new Error('not a PDF'));
  return typedUrl(store, item, 'application/pdf');
}

/** An item is a picture or a PDF, never both: one address per item and state. */
function typedUrl(store: AppStore, item: FileItem, type: string): Promise<string> {
  const k = key(item);
  const cached = pictures.get(k);
  if (cached) {
    pictures.delete(k);
    pictures.set(k, cached); // most recently used last
    return cached;
  }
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

/** Drops the cached addresses of an item (deleted, or its copy removed). */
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
