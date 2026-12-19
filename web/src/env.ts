// What the browser must offer, and the rule that only one tab runs the device.

import { DEVICE_LOCK } from './backend/config';
import { setHeifDecodes } from './format';
import type { Language } from './i18n';

/**
 * The browser has what the web device needs: a secure context, WebAssembly
 * in a module worker, the origin private file system, IndexedDB and Web
 * Crypto for the device's key, Web Locks for "one tab", WebSocket and
 * `fetch` to reach the other devices. (Whether workers get synchronous file
 * access, which only a worker can tell, is checked by the worker itself:
 * the device then fails to start with `unsupported`.)
 */
export function browserSupported(): boolean {
  const g = globalThis as typeof globalThis & { WebAssembly?: { instantiate?: unknown } };
  return (
    g.isSecureContext === true &&
    typeof g.WebAssembly === 'object' &&
    typeof g.WebAssembly.instantiate === 'function' &&
    typeof Worker === 'function' &&
    typeof WebSocket === 'function' &&
    typeof fetch === 'function' &&
    typeof indexedDB === 'object' &&
    indexedDB !== null &&
    typeof crypto?.subtle?.generateKey === 'function' &&
    typeof navigator !== 'undefined' &&
    typeof navigator.locks?.request === 'function' &&
    typeof navigator.locks.query === 'function' &&
    typeof navigator.storage?.getDirectory === 'function'
  );
}

/**
 * Whoever runs the device holds its Web Lock (`DEVICE_LOCK`): the worker of
 * the real backend for as long as it lives, the page itself for the
 * development fake (`holdDeviceLock`). So "another tab runs the device" has
 * one meaning for the page and the core.
 *
 * Resolves true when no tab runs the device right now, false when one does.
 * With `wait`, resolves (true) only once that tab has let go. The lock is
 * not kept: starting the backend takes it.
 */
export async function deviceFree(wait: boolean): Promise<boolean> {
  if (wait) {
    await navigator.locks.request(DEVICE_LOCK, () => undefined);
    return true;
  }
  const { held } = await navigator.locks.query();
  return !(held ?? []).some((lock) => lock.name === DEVICE_LOCK);
}

/**
 * For a backend that runs in the page (the development fake): takes the
 * device's lock for the life of the page. False when another tab has it.
 * Asking again in a page that holds it is true.
 */
let holding: Promise<boolean> | null = null;
export function holdDeviceLock(): Promise<boolean> {
  holding ??= new Promise<boolean>((resolve) => {
    void navigator.locks.request(DEVICE_LOCK, { ifAvailable: true }, (lock) => {
      if (!lock) {
        holding = null;
        resolve(false);
        return undefined;
      }
      resolve(true);
      // Held until the page goes away.
      return new Promise<void>(() => {});
    });
  });
  return holding;
}

/** An 8 × 8 HEIC picture (496 bytes, made with `sips`), base64. */
const HEIC_SAMPLE =
  'AAAAJGZ0eXBoZWljAAAAAG1pZjFNaVBybWlhZk1pSEJoZWljAAABhm1ldGEAAAAAAAAAIWhkbHIAAAAAAAAAAHBpY3QAAAAAAAAA' +
  'AAAAAAAAAAAAJGRpbmYAAAAcZHJlZgAAAAAAAAABAAAADHVybCAAAAABAAAADnBpdG0AAAAAAAEAAAAjaWluZgAAAAAAAQAAABVp' +
  'bmZlAgAAAAABAABodmMxAAAAAOZpcHJwAAAAxWlwY28AAAATY29scm5jbHgAAgACAAaAAAAADGNsbGkAywBAAAAAFGlzcGUAAAAA' +
  'AAAACAAAAAgAAAAJaXJvdAAAAAAQcGl4aQAAAAADCAgIAAAAcWh2Y0MBA3AAAACwAAAAAAAe8AD8/fj4AAALA6AAAQAXQAEMAf//' +
  'A3AAAAMAsAAAAwAAAwAecCShAAEAI0IBAQNwAAADALAAAAMAAAMAHqAUIEHAmw7iHuRZVNwICBgCogABAAlEAcBnLIRFNkAAAAAZ' +
  'aXBtYQAAAAAAAAABAAEGgQIDBYaEAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAAboAAAA2AAAAAW1kYXQAAAAAAAAARgAAADIoAa+i' +
  '5vcKH/+hD0G5Ej+NMKav4N9/vM9e1RLMKG50bzKJ4v6/lWd0gbR60VS7LKFz4A==';

/**
 * Whether an `<img>` of this browser decodes `base64` as `type`. Asked the
 * way pictures are shown (a blob address, which the page's policy allows),
 * so the answer is about exactly that. False after two seconds without one.
 */
export async function decodesPicture(base64: string, type: string): Promise<boolean> {
  if (typeof Image !== 'function' || typeof URL.createObjectURL !== 'function') return false;
  const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
  const url = URL.createObjectURL(new Blob([bytes], { type }));
  return new Promise<boolean>((resolve) => {
    const img = new Image();
    const done = (yes: boolean): void => {
      URL.revokeObjectURL(url);
      resolve(yes);
    };
    img.onload = () => done(img.naturalWidth > 0);
    img.onerror = () => done(false);
    setTimeout(() => done(false), 2000);
    img.src = url;
  });
}

/**
 * Whether this browser shows a PDF itself, in its built-in reader, when a
 * tab is opened on one. False where it would download the file instead
 * (the reader is switched off, or the browser has none).
 */
export function showsPdf(): boolean {
  return typeof navigator !== 'undefined' && navigator.pdfViewerEnabled === true;
}

/**
 * Finds out which of the picture types that only some browsers decode this
 * one does (HEIC and HEIF: Safari), and tells `format.ts`. Awaited before
 * the first conversation is drawn, so a picture is a picture from the start.
 */
export async function findPictureTypes(): Promise<void> {
  // Never fails: starting the device waits for this.
  setHeifDecodes(await decodesPicture(HEIC_SAMPLE, 'image/heic').catch(() => false));
}

/**
 * A name for this browser device the first time it starts: "Chrome on Mac".
 * Every caller passes the browser's language (`browserLanguage`), never one
 * picked in Settings, so the name given to the core stays the same.
 */
export function defaultDeviceName(language: Language): string {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua)
    ? 'Edge'
    : /Firefox\//.test(ua)
      ? 'Firefox'
      : /Chrome\//.test(ua)
        ? 'Chrome'
        : /Safari\//.test(ua)
          ? 'Safari'
          : 'Browser';
  const os = /Windows/.test(ua)
    ? 'Windows'
    : /Mac OS X|Macintosh/.test(ua)
      ? 'Mac'
      : /Android/.test(ua)
        ? 'Android'
        : /iPhone|iPad/.test(ua)
          ? 'iPhone'
          : /CrOS/.test(ua)
            ? 'Chromebook'
            : /Linux/.test(ua)
              ? 'Linux'
              : '';
  if (!os) return browser;
  const named: Record<Language, string> = {
    zh: `${os} 上的 ${browser}`,
    'zh-Hant': `${os} 上的 ${browser}`,
    en: `${browser} on ${os}`,
    ja: `${os} の ${browser}`,
  };
  return named[language];
}

/** A Mac, iPhone or iPad: shortcuts use ⌘ where other systems use Ctrl. */
export function isApplePlatform(): boolean {
  if (typeof navigator === 'undefined') return false;
  const hint = (navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform;
  return /mac|iphone|ipad|ipod/i.test(hint || navigator.platform || '') || /Macintosh|iPhone|iPad/.test(navigator.userAgent);
}

/** The part of `StorageManager` that persisting needs. */
export interface PersistStorage {
  persisted(): Promise<boolean>;
  persist(): Promise<boolean>;
}

/**
 * Makes `ask(paired)`: once this device has other devices, asks the browser
 * once per page load to keep its data (`navigator.storage.persist()`) unless
 * it already does. Never before pairing, never waits, ignores the answer
 * and any failure.
 */
export function persistentStorageRequester(
  storage: () => PersistStorage | undefined,
): (paired: boolean) => Promise<void> {
  let asked = false;
  return async (paired) => {
    if (!paired || asked) return;
    asked = true;
    try {
      const s = storage();
      if (!s || (await s.persisted())) return;
      const granted = await s.persist();
      if (import.meta.env.DEV) console.info(`[dev] persistent storage requested: ${granted ? 'granted' : 'not granted'}`);
    } catch {
      // Not offered here (private window, old browser): nothing to do.
    }
  };
}

/** Call with whether this device has other devices; fire and forget. */
export const requestPersistentStorage = persistentStorageRequester(() =>
  typeof navigator !== 'undefined' && typeof navigator.storage?.persist === 'function' ? navigator.storage : undefined,
);
