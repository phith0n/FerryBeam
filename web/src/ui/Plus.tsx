// FerryBeam Plus: the card at the top of Settings, and the dialog it opens
// (what Plus gives, or until when it is on, and the field for a code).

import type { JSX } from 'preact';
import { useEffect, useRef, useState } from 'preact/hooks';
import { BackendError, type Plan } from '../backend/backend';
import { formatDate, formatLimit, WEB_MAX_FILE_BYTES } from '../format';
import { errorText, t } from '../i18n';
import { useStore } from './hooks';
import { Icon, type IconName } from './icons';
import { Dialog, Spinner } from './overlays';

/** What a code that could not be redeemed says under the field. */
export function redeemErrorText(e: unknown): string {
  if (!(e instanceof BackendError)) return t.errGeneric;
  return e.code === 'network' ? t.plusCodeFailed : errorText(e.code);
}

/** What the dialog lists while a plan is on. */
export function activeRows(plan: Plan): string[] {
  return [
    t.plusFaster,
    plan.relay_file_cap === null ? t.plusLarger : t.plusFilesUpTo(formatLimit(Math.max(WEB_MAX_FILE_BYTES, plan.relay_file_cap))),
    t.plusOnDevices,
  ];
}

export function PlusCard(): JSX.Element {
  const store = useStore();
  const [open, setOpen] = useState(false);
  const plan = store.plan;
  return (
    <>
      <button class={`plus-card${plan ? ' on' : ''}`} type="button" aria-haspopup="dialog" onClick={() => setOpen(true)}>
        <span class={`plus-tile${plan ? '' : ' solid'}`}>
          <Icon name="bolt" size={24} class="bolt" />
        </span>
        <span class="grow">
          <span class="title t-title-m">{plan ? t.plusOn : 'FerryBeam Plus'}</span>
          <span class="detail t-body-s">{plan ? t.plusActiveUntil(formatDate(plan.expires_at_ms)) : t.plusCardBody}</span>
        </span>
        <span class="chevron">
          <Icon name="chevron" />
        </span>
      </button>
      {open && <PlusDialog onClose={() => setOpen(false)} />}
    </>
  );
}

function PlusDialog(props: { onClose: () => void }): JSX.Element {
  const store = useStore();
  const [entering, setEntering] = useState(false);
  const [done, setDone] = useState(false);
  const plan = store.plan;
  const enter = (): void => {
    setDone(false);
    setEntering(true);
  };
  return (
    <Dialog title="FerryBeam Plus" onClose={props.onClose} closeButton class="full-on-phone">
      <div class="plus-hero">
        <span class="plus-tile solid">
          <Icon name="bolt" size={38} class="bolt" />
        </span>
        <h3 class="t-headline">{plan ? t.plusOn : t.plusHeadline}</h3>
        <p>{plan ? t.plusActiveUntil(formatDate(plan.expires_at_ms)) : t.plusTagline}</p>
      </div>
      {plan ? (
        <ul class="plus-rows on">
          {activeRows(plan).map((title) => (
            <Row key={title} icon="check" title={title} />
          ))}
        </ul>
      ) : (
        <ul class="plus-rows">
          <Row icon="globe" title={t.plusFaster} body={t.plusFasterBody} />
          <Row icon="file" title={t.plusLarger} body={t.plusLargerBody} />
          <Row icon="devices" title={t.plusDevices} body={t.plusDevicesBody} />
        </ul>
      )}
      <div class="plus-done" role="status">
        {done ? t.plusActivated : ''}
      </div>
      <div class="plus-foot">
        {entering ? (
          <CodeForm
            extend={plan !== null}
            onDone={() => {
              setEntering(false);
              setDone(true);
            }}
          />
        ) : (
          <button class={`btn ${plan ? 'btn-text' : 'btn-filled'}`} type="button" onClick={enter}>
            {plan ? t.plusAnotherCode : t.plusHaveCode}
          </button>
        )}
      </div>
    </Dialog>
  );
}

function Row(props: { icon: IconName; title: string; body?: string }): JSX.Element {
  return (
    <li>
      <span class="plus-tile">
        <Icon name={props.icon} size={props.body ? 20 : 16} />
      </span>
      <div>
        <div class="title">{props.title}</div>
        {props.body && <p class="t-body-s">{props.body}</p>}
      </div>
    </li>
  );
}

/** The field for a code; `extend`: a plan is on already. */
function CodeForm(props: { extend: boolean; onDone: () => void }): JSX.Element {
  const store = useStore();
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => field.current?.focus({ preventScroll: true }), []);
  // The button stays in view on a short screen, also under an error.
  useEffect(() => form.current?.scrollIntoView({ block: 'end' }), [error]);

  const redeem = async (e: Event): Promise<void> => {
    e.preventDefault();
    if (busy || !code.trim()) return;
    setBusy(true);
    setError(null);
    try {
      await store.redeemCode(code.trim());
      props.onDone();
    } catch (err) {
      setError(redeemErrorText(err));
      setBusy(false);
    }
  };

  return (
    <form ref={form} onSubmit={redeem}>
      <label class="t-label-m" for="plus-code">
        {t.plusCode}
      </label>
      <input
        ref={field}
        id="plus-code"
        class={`field mono${error ? ' invalid' : ''}`}
        value={code}
        readOnly={busy}
        spellcheck={false}
        autocomplete="off"
        autocapitalize="characters"
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? 'plus-error' : props.extend ? 'plus-hint' : undefined}
        onInput={(e) => {
          setCode((e.target as HTMLInputElement).value);
          setError(null);
        }}
      />
      {error ? (
        <p id="plus-error" class="field-error" role="alert">
          {error}
        </p>
      ) : (
        props.extend && (
          <p id="plus-hint" class="field-hint">
            {t.plusAddCode}
          </p>
        )
      )}
      <button class="btn btn-filled" type="submit" disabled={busy || !code.trim()}>
        {busy && <Spinner />}
        {props.extend ? t.plusExtend : t.plusTurnOn}
      </button>
    </form>
  );
}
