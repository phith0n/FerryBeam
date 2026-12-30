// Development builds only: buttons that make the fake backend's special
// states happen. Loaded behind `import.meta.env.DEV` (main.tsx).

import { render, type JSX } from 'preact';
import { useState } from 'preact/hooks';
import type { FakeControls } from '../backend/fake';

const MiB = 1024 * 1024;

function Panel(props: { c: FakeControls }): JSX.Element {
  const [open, setOpen] = useState(false);
  const [, bump] = useState(0);
  const c = props.c;
  const others = c.others();
  const button = (label: string, run: () => void): JSX.Element => (
    <button
      class="btn btn-outlined btn-compact"
      type="button"
      style={{ width: '100%', justifyContent: 'flex-start', background: 'var(--paper)' }}
      onClick={() => {
        run();
        bump((n) => n + 1);
      }}
    >
      {label}
    </button>
  );
  if (!open) {
    return (
      <button class="btn btn-outlined btn-compact" type="button" style={{ background: 'var(--paper)' }} onClick={() => setOpen(true)}>
        Dev
      </button>
    );
  }
  return (
    <div
      style={{
        display: 'grid',
        gap: '4px',
        width: '230px',
        maxHeight: '80vh',
        overflowY: 'auto',
        padding: '8px',
        borderRadius: '12px',
        background: 'var(--fog)',
        border: '1px solid var(--line)',
        boxShadow: 'var(--shadow)',
      }}
    >
      {button('Close panel', () => setOpen(false))}
      {button('Incoming text', () => c.incomingText())}
      {button('Incoming text to all', () => c.incomingText(undefined, undefined, true))}
      {button('Incoming file 3 MB', () => c.incomingFile(3 * MiB))}
      {button('Incoming file 40 MB (asks)', () => c.incomingFile(40 * MiB))}
      {button('Incoming file 300 MB (too large)', () => c.incomingFile(300 * MiB))}
      {button('Incoming 3 pictures', () => c.incomingPictures(3))}
      {button('Incoming 12 pictures', () => c.incomingPictures(12))}
      {button('Pairing request', () => c.pairingRequest())}
      {button('Phone scanned the QR code', () => c.qrScanned())}
      {button('Removed from devices', () => c.removedFromCircle())}
      {button('Background error (mailbox full)', () => c.backgroundError('mailbox_full'))}
      {button(c.serviceReachable() ? 'Server: make unreachable' : 'Server: make reachable', () =>
        c.setServiceReachable(!c.serviceReachable()),
      )}
      {button('Plus: on (from another device)', () =>
        c.setPlan({ expires_at_ms: Date.now() + 30 * 86_400_000, relay_file_cap: 1024 * MiB }),
      )}
      {button('Plus: ended', () => c.setPlan(null))}
      {others.map((m) =>
        button(`${m.name}: ${m.state === 'offline' ? 'go online' : 'go offline'}`, () =>
          c.setPeerState(m.id, m.state === 'offline' ? 'relay' : 'offline'),
        ),
      )}
    </div>
  );
}

export function mountDevPanel(controls: FakeControls): void {
  const host = document.createElement('div');
  host.className = 'dev-panel';
  document.body.append(host);
  render(<Panel c={controls} />, host);
}
