// Which device this page is and which servers its node talks to. Decided
// when the page is built; nothing here can be changed at run time.

import type { CoreStartOptions } from './protocol';

/**
 * One device per origin. The name is that of the Web Lock held by whoever
 * runs the device, and of its folder and database in the browser's storage
 * (`ferrybeam/<profile>`, see `crates/ferrybeam-web/src/boot.rs`).
 */
export const PROFILE = 'default';

/** The Web Lock of the device: held by the worker that runs it, for as long as it lives. */
export const DEVICE_LOCK = `ferrybeam/${PROFILE}`;

/**
 * True only in the production build (`npm run build`): the node uses
 * FerryBeam's relay and server. Every other build (the development server,
 * `--mode e2e`) never touches them: its node uses iroh's public relays and
 * no server, or what `VITE_FB_RELAY` / `VITE_FB_SERVER` named when it was
 * built. Those variables are not read in the production build.
 */
export const OFFICIAL_SERVICES = import.meta.env.PROD && import.meta.env.MODE === 'production';

/**
 * The relay of builds other than production when `VITE_FB_RELAY` is not set:
 * one of iroh's public relays, named without the trailing dot that iroh's own
 * list puts after its host names. Safari refuses host names that end in a
 * dot; it is the same server, so devices on iroh's list still meet this one.
 */
const TEST_RELAY = 'https://aps1-1.relay.n0.iroh.link';

export function coreStartOptions(deviceName: string): CoreStartOptions {
  if (OFFICIAL_SERVICES) return { device_name: deviceName, official_services: true };
  return {
    device_name: deviceName,
    official_services: false,
    relay: import.meta.env.VITE_FB_RELAY || TEST_RELAY,
    server_url: import.meta.env.VITE_FB_SERVER || null,
  };
}
