// "FerryBeam Plus" in Settings: whether a plan covers this device, until
// when, and the field for an activation code.

import type { JSX } from 'preact';
import { useState } from 'preact/hooks';
import { BackendError } from '../backend/backend';
import { formatDate } from '../format';
import { errorText, t } from '../i18n';
import { useStore } from './hooks';
import { Spinner } from './overlays';

/** What a code that could not be redeemed says under the field. */
export function redeemErrorText(e: unknown): string {
  if (!(e instanceof BackendError)) return t.errGeneric;
  return e.code === 'network' ? t.plusCodeFailed : errorText(e.code);
}

export function PlusCard(): JSX.Element {
  const store = useStore();
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const plan = store.plan;

  const redeem = async (e: Event): Promise<void> => {
    e.preventDefault();
    if (busy || !code.trim()) return;
    setBusy(true);
    setDone(false);
    setError(null);
    try {
      await store.redeemCode(code.trim());
      setCode('');
      setDone(true);
    } catch (err) {
      setError(redeemErrorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form class="paper plus" onSubmit={redeem}>
      {plan ? (
        <p class="t-title-s">{t.plusActiveUntil(formatDate(plan.expires_at_ms))}</p>
      ) : (
        <p class="t-body-s">{t.plusIntro}</p>
      )}
      <label class="t-label-m" for="plus-code">
        {plan ? t.plusAddCode : t.plusCode}
      </label>
      <div class="plus-code">
        <input
          id="plus-code"
          class={`field mono${error ? ' invalid' : ''}`}
          value={code}
          disabled={busy}
          spellcheck={false}
          autocomplete="off"
          autocapitalize="characters"
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? 'plus-error' : undefined}
          onInput={(e) => {
            setCode((e.target as HTMLInputElement).value);
            setDone(false);
            setError(null);
          }}
        />
        <button class="btn btn-filled" type="submit" disabled={busy || !code.trim()}>
          {busy && <Spinner />}
          {t.plusActivate}
        </button>
      </div>
      {error && (
        <p id="plus-error" class="field-error" role="alert">
          {error}
        </p>
      )}
      <p class="field-hint" role="status">
        {done ? t.plusActivated : ''}
      </p>
    </form>
  );
}
