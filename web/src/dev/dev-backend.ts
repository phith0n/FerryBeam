// Development builds only (imported behind `import.meta.env.DEV`).
//
// `?fake=<scenario>` picks how the fake starts:
//   paired (default) three devices and some history
//   fresh            a new device with nobody to talk to (the first-run page)
//   start_failed     the node cannot open its data
//   locked           the node reports another tab holding the device
//   unsupported      the browser check fails

import { FakeBackend, type FakeScenario } from '../backend/fake';
import type { BackendHandle } from '../app-entry';

export function devScenario(): FakeScenario | 'unsupported' {
  const value = new URLSearchParams(location.search).get('fake');
  switch (value) {
    case 'fresh':
    case 'start_failed':
    case 'locked':
    case 'unsupported':
      return value;
    default:
      return 'paired';
  }
}

export function createDevBackend(): BackendHandle {
  const scenario = devScenario();
  const fake = new FakeBackend({ scenario: scenario === 'unsupported' ? 'paired' : scenario });
  return { backend: fake, controls: fake.controls };
}
