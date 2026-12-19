// What the browser must offer, and the rule that only one tab runs the device.

import { DEVICE_LOCK } from './backend/config';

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

/**
 * A name for this browser device the first time it starts: "Chrome on Mac".
 * Every caller passes the browser's language (`browserLanguage`), never one
 * picked in Settings, so the name given to the core stays the same.
 */
export function defaultDeviceName(zh: boolean): string {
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
  return zh ? `${os} 上的 ${browser}` : `${browser} on ${os}`;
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
