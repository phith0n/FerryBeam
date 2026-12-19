// The Content-Security-Policy of the built page and of the worker that runs
// the device, and the hosts the node may contact. Used by `vite.config.ts`
// (the policy is fixed when the page is built) and checked by
// `src/backend/csp.test.ts` against the core's own constants.

/** `OFFICIAL_RELAY` in `crates/ferrybeam-core/src/config.rs`. */
export const OFFICIAL_RELAY = 'https://relay.ferrybeam.com';
/** `OFFICIAL_SERVER` in `crates/ferrybeam-core/src/config.rs`. */
export const OFFICIAL_SERVER = 'https://api.ferrybeam.com';

export interface ServiceOverrides {
  /** `VITE_FB_RELAY` */
  relay?: string;
  /** `VITE_FB_SERVER` */
  server?: string;
}

/**
 * What the node connects to:
 *
 * - its relay: a WebSocket (`wss://<relay>/relay`) that carries everything
 *   between devices, and an HTTPS request the relay answers to be measured
 *   (`https://<relay>/ping`);
 * - the server's HTTPS API (`https://<server>/v1/...`).
 *
 * The production build (`mode === 'production'`) lists FerryBeam's own and
 * ignores `overrides`. Any other build lists what it was built to use
 * (`VITE_FB_RELAY`, `VITE_FB_SERVER`).
 */
export function connectSources(mode: string, overrides: ServiceOverrides = {}): string[] {
  const relay = (url: string): string[] => {
    const { protocol, host } = new URL(url);
    return [`${protocol}//${host}`, `${protocol === 'http:' ? 'ws:' : 'wss:'}//${host}`];
  };
  const origin = (url: string): string => new URL(url).origin;
  if (mode === 'production') return [...relay(OFFICIAL_RELAY), origin(OFFICIAL_SERVER)];
  // Without a relay of its own such a build uses iroh's public relays. Their
  // addresses end in a dot (`https://euc1-1.relay.n0.iroh.link./`), which a
  // policy cannot name: a host with a trailing dot matches no source
  // expression. So a test build allows the schemes instead.
  if (!overrides.relay) return ['https:', 'wss:'];
  const sources = relay(overrides.relay);
  if (overrides.server) sources.push(origin(overrides.server));
  return sources;
}

/**
 * The policy: nothing from other origins, no inline script or style, no
 * `eval`; WebAssembly may be compiled (`'wasm-unsafe-eval'`); connections
 * only to this origin and `connect`. It has to reach the browser as an HTTP
 * header on every response, the worker's script included: a worker takes
 * its policy from the response its script came with, not from the page.
 * The built page carries it in a `<meta>` as well.
 */
export function contentSecurityPolicy(connect: string[]): string {
  return [
    "default-src 'self'",
    "script-src 'self' 'wasm-unsafe-eval'",
    "style-src 'self'",
    "img-src 'self' blob:",
    `connect-src ${["'self'", ...connect].join(' ')}`,
    "worker-src 'self'",
    "font-src 'none'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
  ].join('; ');
}
