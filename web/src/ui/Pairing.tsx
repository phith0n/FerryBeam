// This device's codes (QR and text) and the field for the other device's
// code: one panel for both devices of a pairing, as the app's add-device page.
// Which device joins the other is worked out by the core; nothing here asks.

import type { JSX } from 'preact';
import { useEffect, useRef, useState } from 'preact/hooks';
import { BackendError, type TicketKind } from '../backend/backend';
import { errorText, t } from '../i18n';
import { useStore } from './hooks';
import { Icon } from './icons';
import { Dialog, Spinner, toast } from './overlays';
import { QrCode } from './QrCode';
import { visibleTicketPart } from './pairing-code';

/** A new QR code this often; the one before stays valid as long again. */
const QR_EVERY = 30_000;
/** A new text code a little before the ten minutes of the one shown are up. */
const TEXT_EVERY = 9.5 * 60_000;

/** This device's QR code (replaced every half minute) and its text code. */
export function OwnCodes(): JSX.Element {
  const store = useStore();
  const [qr, setQr] = useState<string | null>(null);
  const [text, setText] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const alive = useRef(true);
  const have = useRef<{ qr: string | null; text: string | null }>({ qr: null, text: null });

  useEffect(() => {
    alive.current = true;
    let qrTimer: ReturnType<typeof setInterval> | undefined;
    let textTimer: ReturnType<typeof setInterval> | undefined;

    const make = async (kind: TicketKind): Promise<void> => {
      try {
        const ticket = await store.createPairingTicket(kind);
        if (!alive.current) return;
        // A QR code made while the page went out of sight is not shown.
        if (kind === 'qr' && document.hidden) return;
        have.current[kind] = ticket;
        if (kind === 'qr') setQr(ticket);
        else setText(ticket);
      } catch {
        // The code on screen stays until it runs out; with none, say so.
        if (alive.current && !have.current[kind]) setFailed(true);
      }
    };

    const startQr = (): void => {
      clearInterval(qrTimer);
      // Out of sight (a page opened in a background tab): no code until the
      // page is shown, which `visibility` below waits for.
      if (document.hidden) return;
      void make('qr');
      qrTimer = setInterval(() => void make('qr'), QR_EVERY);
    };

    setFailed(false);
    startQr();
    void make('text');
    textTimer = setInterval(() => void make('text'), TEXT_EVERY);

    // Out of sight nobody can scan it: take the QR code away and stop making
    // new ones; a new one at once when the page is back. The text code stays
    // (it may be on its way to the other device in a chat).
    const visibility = (): void => {
      if (document.hidden) {
        clearInterval(qrTimer);
        have.current.qr = null;
        setQr(null);
      } else {
        startQr();
      }
    };
    document.addEventListener('visibilitychange', visibility);
    // A code on screen that was used up or voided: show a new one.
    const off = store.onTicketSpent((kind) => {
      if (kind === 'qr' && document.hidden) return;
      void make(kind);
    });

    return () => {
      alive.current = false;
      clearInterval(qrTimer);
      clearInterval(textTimer);
      document.removeEventListener('visibilitychange', visibility);
      off();
      // The codes this panel showed stop working with it.
      void store.voidPairingTickets().catch(() => {});
    };
  }, [attempt]);

  if (failed && !text) {
    return (
      <div class="pairing" style={{ alignItems: 'center' }}>
        <p>{t.pairTicketFailed}</p>
        <button class="btn btn-outlined" type="button" onClick={() => setAttempt(attempt + 1)}>
          {t.retry}
        </button>
      </div>
    );
  }

  const copy = async (): Promise<void> => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      toast(t.pairTicketCopied);
    } catch {
      toast(t.errGeneric);
    }
  };

  return (
    <div class="pairing">
      <div class="qr-wrap">{qr ? <QrCode data={qr} label={t.pairQr} /> : <Spinner />}</div>
      <div class="code-row">
        {/* Only the visible part is ever rendered: nothing here completes the code. */}
        <span class="code" aria-label={t.pairCodeHidden}>
          {text ? `${visibleTicketPart(text)}…••••••••` : ''}
        </span>
        <button class="btn btn-text btn-compact" type="button" disabled={!text} onClick={copy}>
          <Icon name="copy" size={16} />
          {t.pairCopyTicket}
        </button>
      </div>
    </div>
  );
}

/** The other device's code, pasted. Closes over `onPaired` when the two are together. */
export function PasteCode(props: { onPaired?: () => void }): JSX.Element {
  const store = useStore();
  const [value, setValue] = useState('');
  const [error, setError] = useState<string | null>(null);
  const busy = store.pairing !== null;

  const submit = async (e: Event): Promise<void> => {
    e.preventDefault();
    if (busy || !value.trim()) return;
    setError(null);
    try {
      await store.pair(value);
      props.onPaired?.();
    } catch (err) {
      setError(err instanceof BackendError ? errorText(err.code) : t.pairJoinFailed);
    }
  };

  return (
    <form class="pair-paste" onSubmit={submit}>
      <label class="t-label-m" for="pair-code">
        {t.pairOrPaste}
      </label>
      <textarea
        id="pair-code"
        class={`field mono${error ? ' invalid' : ''}`}
        rows={2}
        spellcheck={false}
        autocomplete="off"
        autocapitalize="off"
        placeholder="ferrybeam:pair:…"
        value={value}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? 'pair-error' : undefined}
        onInput={(e) => {
          setValue((e.target as HTMLTextAreaElement).value);
          setError(null);
        }}
      />
      {error && (
        <p id="pair-error" class="field-error" role="alert">
          {error}
        </p>
      )}
      <div class="foot">
        {busy && <Spinner />}
        <button class="btn btn-filled" type="submit" disabled={busy || !value.trim()}>
          {busy ? t.pairAdding : t.pairAdd}
        </button>
      </div>
    </form>
  );
}

/** "Add device" over the main screen. Closes once a pairing completes. */
export function AddDeviceDialog(props: { onClose: () => void }): JSX.Element {
  const store = useStore();
  useEffect(() => store.onNotice((n) => n.kind === 'paired' && props.onClose()), []);
  return (
    <Dialog title={t.addDevice} onClose={props.onClose} closeButton class="wide full-on-phone">
      <p class="t-body-s" style={{ fontSize: '14px', marginBottom: '16px' }}>
        {t.pairHowTo}
      </p>
      <OwnCodes />
      <hr style={{ border: 0, borderTop: '1px solid var(--line)', margin: '20px 0' }} />
      <PasteCode onPaired={props.onClose} />
      <div style={{ height: '16px' }} />
    </Dialog>
  );
}
