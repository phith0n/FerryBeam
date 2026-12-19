// The first page of a new browser device: its QR code for the phone app to
// scan, and a field for a code from another device. No questions before it.

import type { JSX } from 'preact';
import { t } from '../i18n';
import { useStore } from './hooks';
import { ServiceDownBanner } from './Home';
import { OwnCodes, PasteCode } from './Pairing';

/** This browser and a phone, joined the way the web version connects: through the server. */
function RouteArt(): JSX.Element {
  return (
    <svg class="route-art" width="232" height="56" viewBox="0 0 232 56" fill="none" aria-hidden="true">
      <rect x="1" y="6" width="44" height="44" rx="10" fill="var(--paper)" />
      <rect x="187" y="6" width="44" height="44" rx="10" fill="var(--paper)" />
      <g stroke="currentColor" stroke-width="2" stroke-linecap="round">
        <line x1="56" y1="28" x2="104" y2="28" stroke-dasharray="3 5" />
        <line x1="128" y1="28" x2="176" y2="28" stroke-dasharray="3 5" />
        <circle cx="116" cy="28" r="6" fill="var(--fog)" />
      </g>
      <g transform="translate(11 16)" stroke="var(--ink-soft)" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">
        <path d="M12 20.5a8.5 8.5 0 1 0 0-17 8.5 8.5 0 0 0 0 17ZM3.5 12h17M12 3.5c2.4 2.3 3.5 5.2 3.5 8.5s-1.1 6.2-3.5 8.5c-2.4-2.3-3.5-5.2-3.5-8.5s1.1-6.2 3.5-8.5Z" />
      </g>
      <g transform="translate(197 16)" stroke="var(--ink-soft)" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">
        <path d="M7.5 3h9v18h-9zM11 18h2" />
      </g>
    </svg>
  );
}

export function FirstRun(): JSX.Element {
  const store = useStore();
  return (
    <main class="first-run">
      {store.serviceDown && (
        <div class="first-run-alert">
          <ServiceDownBanner />
        </div>
      )}
      <section class="intro">
        <div class="wordmark" style={{ padding: 0 }}>
          FerryBeam
        </div>
        <h1 class="t-headline">{t.firstRunTitle}</h1>
        <p>{t.firstRunScan}</p>
        <div style={{ marginTop: '28px' }}>
          <RouteArt />
        </div>
        <p class="note">{t.firstRunNote}</p>
      </section>
      <section class="sheet" aria-label={t.addDevice}>
        <OwnCodes />
        <hr style={{ border: 0, borderTop: '1px solid var(--line)', margin: '22px 0 18px' }} />
        <p class="t-body-s" style={{ margin: '0 0 12px' }}>
          {t.firstRunOr}
        </p>
        <PasteCode />
      </section>
    </main>
  );
}
