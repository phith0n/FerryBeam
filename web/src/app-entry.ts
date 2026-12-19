// Where the page gets its backend. Swap in another one here, and only here.

import { BackendError, type Backend } from './backend/backend';
import type { FakeControls } from './backend/fake';
import { WorkerBackend } from './backend/worker-backend';
import { holdDeviceLock } from './env';

export interface BackendHandle {
  backend: Backend;
  /** Development builds only: makes the fake backend's special states happen. */
  controls?: FakeControls;
}

/**
 * Development with the in-memory fake (`npm run dev`), chosen at compile
 * time, so no other build contains it. `npm run dev:core` is a development
 * build too, but runs the real backend.
 */
const FAKE = import.meta.env.DEV && import.meta.env.MODE !== 'core';

/**
 * THE single factory for the page's backend.
 *
 * - `npm run dev`: the in-memory fake (`backend/fake.ts`). It runs in the
 *   page, so the page holds the device's lock itself.
 * - Every other build: the real backend (`backend/worker-backend.ts`), which
 *   runs the core (WebAssembly) in a dedicated worker. Which servers its
 *   node talks to is decided in `backend/config.ts`.
 */
export async function createBackend(): Promise<BackendHandle> {
  if (FAKE) {
    if (!(await holdDeviceLock())) {
      throw new BackendError('data_dir_locked', 'another tab runs the device');
    }
    const { createDevBackend } = await import('./dev/dev-backend');
    return createDevBackend();
  }
  const backend = new WorkerBackend();
  if (import.meta.env.DEV) {
    // For whoever checks a browser from the console: `await ferrybeam.selfTest()`.
    (globalThis as { ferrybeam?: unknown }).ferrybeam = { selfTest: () => backend.selfTest() };
  }
  return { backend };
}

/** Development builds only: pretend the browser lacks what FerryBeam needs. */
export async function devForcesUnsupported(): Promise<boolean> {
  if (FAKE) {
    const { devScenario } = await import('./dev/dev-backend');
    return devScenario() === 'unsupported';
  }
  return false;
}
