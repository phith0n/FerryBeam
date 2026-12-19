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
