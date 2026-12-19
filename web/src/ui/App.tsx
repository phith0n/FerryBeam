// The page before and around the device: unsupported browser, another tab
// running it, starting, failed to start; then the shell.

import type { JSX } from 'preact';
import { useEffect, useState } from 'preact/hooks';
import { defaultDeviceName } from '../env';
import { browserLanguage, startFailureText, t } from '../i18n';
import type { AppStore } from '../state/store';
import { StoreContext, usePrefs, useStore } from './hooks';
import { ask, AskHost, Spinner } from './overlays';
import { Shell } from './Shell';

export type Boot =
  | { kind: 'checking' }
  | { kind: 'unsupported' }
  | { kind: 'other_tab' }
  | { kind: 'no_backend'; error: unknown }
  | { kind: 'running'; store: AppStore };

export function App(props: { boot: Boot; onOtherTab: () => void }): JSX.Element {
  // A language picked in Settings: everything below renders again in it.
  usePrefs();
  const { boot } = props;
  switch (boot.kind) {
    case 'checking':
      return <Starting />;
    case 'unsupported':
      return (
        <StatePage title={t.unsupportedTitle}>
          <p>{t.unsupportedBody}</p>
        </StatePage>
      );
    case 'other_tab':
      return <OtherTab />;
    case 'no_backend':
      return (
        <StatePage title={t.startFailed}>
          <Details text={String(boot.error)} />
        </StatePage>
      );
    case 'running':
      return (
        <StoreContext.Provider value={boot.store}>
          <Running onOtherTab={props.onOtherTab} />
        </StoreContext.Provider>
      );
  }
}

function Running(props: { onOtherTab: () => void }): JSX.Element {
  const store = useStore();
  const locked = store.phase === 'failed' && store.startError?.code === 'data_dir_locked';
  useEffect(() => {
    if (locked) props.onOtherTab();
  }, [locked]);
  if (store.phase === 'starting' || locked) return <Starting />;
  if (store.phase === 'failed') return <StartFailed />;
  return <Shell />;
}

function Logo(): JSX.Element {
  return (
    <div class="wordmark" style={{ justifyContent: 'center', padding: 0 }}>
      FerryBeam
    </div>
  );
}

function StatePage(props: { title: string; children?: JSX.Element | JSX.Element[] }): JSX.Element {
  return (
    <main class="state-page">
      <div class="box">
        <Logo />
        <h1 class="t-title-l">{props.title}</h1>
        {props.children}
      </div>
    </main>
  );
}

function Starting(): JSX.Element {
  return (
    <main class="state-page">
      <div class="box" style={{ display: 'grid', justifyItems: 'center', gap: '20px' }}>
        <Logo />
        <Spinner label={t.starting} />
      </div>
    </main>
  );
}

function OtherTab(): JSX.Element {
  return (
    <StatePage title={t.otherTabTitle}>
      <p>{t.otherTabBody}</p>
      <div style={{ display: 'flex', justifyContent: 'center' }}>
        <Spinner />
      </div>
    </StatePage>
  );
}

function Details(props: { text: string }): JSX.Element {
  const [open, setOpen] = useState(false);
  return open ? (
    <pre>{props.text}</pre>
  ) : (
    <button class="btn btn-text" type="button" onClick={() => setOpen(true)}>
      {t.errDetails}
    </button>
  );
}

/** The node could not start. Data it cannot open may be cleared to start over. */
function StartFailed(): JSX.Element {
  const store = useStore();
  const error = store.startError!;
  const recoverable = error.code === 'storage' || error.code === 'key_protector';
  const [busy, setBusy] = useState(false);
  const reset = async (): Promise<void> => {
    const ok = await ask({ title: t.resetDataTitle, body: t.resetDataBody, confirm: t.clear, destructive: true });
    if (!ok) return;
    setBusy(true);
    try {
      await store.backend.reset();
    } catch {
      // The new start says what is wrong.
    }
    await store.init({ device_name: defaultDeviceName(browserLanguage === 'zh') });
    setBusy(false);
  };
  return (
    <StatePage title={recoverable ? t.startFailedStorage : t.startFailed}>
      {!recoverable && startFailureText(error.code) ? <p>{startFailureText(error.code)}</p> : <></>}
      <Details text={`${error.code}\n${error.message}`} />
      {recoverable ? (
        <div style={{ marginTop: '20px' }}>
          <button class="btn btn-filled" type="button" disabled={busy} onClick={() => void reset()}>
            {t.resetData}
          </button>
        </div>
      ) : (
        <></>
      )}
      <AskHost />
    </StatePage>
  );
}
