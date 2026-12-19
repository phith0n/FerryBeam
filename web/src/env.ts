// What the browser must offer, and the rule that only one tab runs the device.

/** The browser has what the web device needs. */
export function browserSupported(): boolean {
  const g = globalThis as typeof globalThis & { WebAssembly?: unknown };
  return (
    typeof g.WebAssembly === 'object' &&
    typeof Worker === 'function' &&
    typeof indexedDB === 'object' &&
    indexedDB !== null &&
    typeof navigator !== 'undefined' &&
    'locks' in navigator &&
    typeof navigator.storage?.getDirectory === 'function' &&
    globalThis.isSecureContext === true &&
    typeof crypto?.subtle === 'object'
  );
}

const LOCK = 'ferrybeam-device';

/**
 * Takes the device lock for the life of this page. Resolves true when this
 * tab holds it; false at once when another tab does. With `wait`, resolves
 * (true) only once the other tab has let go.
 */
export function takeTabLock(wait: boolean): Promise<boolean> {
  return new Promise((resolve) => {
    void navigator.locks.request(LOCK, { ifAvailable: !wait }, (lock) => {
      if (!lock) {
        resolve(false);
        return undefined;
      }
      resolve(true);
      // Held until the page goes away.
      return new Promise<void>(() => {});
    });
  });
}

/** A name for this browser device the first time it starts: "Chrome on Mac". */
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
