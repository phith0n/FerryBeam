// The settings page (app/lib/ui/settings/): this device's name, FerryBeam
// Plus, receiving files, storage, the send key, appearance, the version, and signing this
// browser out. Every row has one default and a person who never opens this
// page gets the best behaviour. Theme, language and the send key belong to
// this browser (state/prefs.ts); the rest is the device's (the core's).

import type { JSX } from 'preact';
import { useEffect, useRef, useState } from 'preact/hooks';
import { BackendError, type CleanupRule } from '../backend/backend';
import { defaultDeviceName, isApplePlatform } from '../env';
import { formatBytes, formatLimit, withoutBidiControls } from '../format';
import { browserLanguage, errorText, t } from '../i18n';
import { prefs, type LanguageChoice, type ThemeChoice } from '../state/prefs';
import { autoDownloadOn, autoDownloadUpTo } from '../state/store';
import { RenameDialog } from './Devices';
import { useKeyboardNorm, usePrefs, useStore } from './hooks';
import { Icon } from './icons';
import { ask, Spinner, toast } from './overlays';
import { PlusCard } from './Plus';
import { sendShortcut } from './send-key';

const APPLE = isApplePlatform();

export function SettingsPage(): JSX.Element {
  const store = useStore();
  const choices = usePrefs();
  const keyboard = useKeyboardNorm();
  const [renaming, setRenaming] = useState(false);
  const self = store.self;

  // Fresh numbers each time the page is opened.
  useEffect(() => {
    void store.loadSettings();
    void store.refreshStorage();
  }, []);

  return (
    <div class="main">
      <div class="page">
        <div class="page-inner">
          <div class="page-head">
            <h1 class="t-title-l">{t.navSettings}</h1>
          </div>

          <h2 class="section-label">{t.thisDevice}</h2>
          <div class="paper">
            <button class="setting-row" type="button" disabled={!self} onClick={() => setRenaming(true)}>
              <span class="grow title">{t.settingsDeviceName}</span>
              <span class="value ellipsis">{self ? withoutBidiControls(self.name) : ''}</span>
              <span class="chevron">
                <Icon name="chevron" />
              </span>
            </button>
          </div>

          <h2 class="section-label">FerryBeam Plus</h2>
          <PlusCard />

          <h2 class="section-label">{t.settingsFiles}</h2>
          <div class="paper">
            <AutoDownloadRow />
          </div>

          <h2 class="section-label">{t.settingsStorage}</h2>
          <StorageCard />

          {keyboard && (
            <>
              <h2 class="section-label">{t.navMessages}</h2>
              <div class="paper">
                <SwitchRow
                  title={t.settingsEnterSends}
                  detail={choices.enterSends ? t.settingsEnterSendsOn : t.settingsEnterSendsOff(sendShortcut(APPLE))}
                  checked={choices.enterSends}
                  onChange={(on) => prefs.set('enterSends', on)}
                />
              </div>
            </>
          )}

          <h2 class="section-label">{t.settingsAppearance}</h2>
          <div class="paper">
            <SelectRow<ThemeChoice>
              title={t.settingsTheme}
              value={choices.theme}
              options={[
                { value: 'system', label: t.themeSystem },
                { value: 'light', label: t.themeLight },
                { value: 'dark', label: t.themeDark },
              ]}
              onChange={(v) => prefs.set('theme', v)}
            />
            <SelectRow<LanguageChoice>
              title={t.settingsLanguage}
              value={choices.language}
              options={[
                { value: 'system', label: t.languageSystem },
                // Each language in its own words.
                { value: 'zh', label: '简体中文', lang: 'zh-CN' },
                { value: 'zh-Hant', label: '繁體中文', lang: 'zh-Hant' },
                { value: 'en', label: 'English', lang: 'en' },
                { value: 'ja', label: '日本語', lang: 'ja' },
              ]}
              onChange={(v) => prefs.set('language', v)}
            />
          </div>

          <h2 class="section-label">{t.settingsAbout}</h2>
          <div class="paper">
            <div class="setting-row">
              <span class="grow title">FerryBeam</span>
              <span class="value num">{t.settingsVersion(__FB_VERSION__)}</span>
            </div>
          </div>

          <ResetDevice />
        </div>
      </div>
      {renaming && self && <RenameDialog current={self.name} onClose={() => setRenaming(false)} />}
    </div>
  );
}

// ------------------------------------------------------------- rows

let rowIds = 0;

/** A row that is one switch: the whole row toggles it. */
function SwitchRow(props: {
  title: string;
  detail: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}): JSX.Element {
  const id = useRef(`setting-${++rowIds}`).current;
  return (
    <button
      class="setting-row"
      type="button"
      role="switch"
      aria-checked={props.checked}
      aria-labelledby={`${id}-title`}
      aria-describedby={`${id}-detail`}
      disabled={props.disabled}
      onClick={() => props.onChange(!props.checked)}
    >
      <span class="grow">
        <span id={`${id}-title`} class="title">
          {props.title}
        </span>
        <span id={`${id}-detail`} class="t-body-s detail">
          {props.detail}
        </span>
      </span>
      <span class="switch" aria-hidden="true">
        <i />
      </span>
    </button>
  );
}

/** A row with a choice from a short list. */
function SelectRow<T extends string>(props: {
  title: string;
  value: T;
  options: { value: T; label: string; lang?: string }[];
  onChange: (value: T) => void;
}): JSX.Element {
  return (
    <label class="setting-row">
      <span class="grow title">{props.title}</span>
      <span class="select">
        <select value={props.value} onChange={(e) => props.onChange((e.target as HTMLSelectElement).value as T)}>
          {props.options.map((o) => (
            <option key={o.value} value={o.value} lang={o.lang}>
              {o.label}
            </option>
          ))}
        </select>
        <Icon name="chevron" size={16} />
      </span>
    </label>
  );
}

/**
 * "Download automatically". In a browser every file comes over the shared
 * relay, where files above the slow-link limit wait for the user anyway: so
 * this is on or off, and says up to which size files come by themselves.
 */
function AutoDownloadRow(): JSX.Element {
  const store = useStore();
  const [busy, setBusy] = useState(false);
  const settings = store.settings;
  const on = settings ? autoDownloadOn(settings) : true;
  const detail = settings && on ? t.settingsAutoDownloadOn(formatLimit(autoDownloadUpTo(settings, store.maxFileBytes))) : on ? '' : t.settingsAutoDownloadOff;
  return (
    <SwitchRow
      title={t.settingsAutoDownload}
      detail={detail}
      checked={on}
      disabled={!settings || busy}
      onChange={(next) => {
        setBusy(true);
        store
          .setAutoDownload(next)
          .catch((e) => toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric))
          .finally(() => setBusy(false));
      }}
    />
  );
}

// ----------------------------------------------------------- storage

const DAY = 24 * 60 * 60;

/**
 * How much space the kept files take, and two clean-ups, each counted
 * first and confirmed. Nothing is ever deleted on its own.
 */
function StorageCard(): JSX.Element {
  const store = useStore();
  const [busy, setBusy] = useState(false);
  const usage = store.storage;

  const clear = async (old: boolean): Promise<void> => {
    const rule: CleanupRule = old ? { older_than: 30 * DAY, exported_only: false } : { older_than: null, exported_only: true };
    setBusy(true);
    try {
      // What it would free, for the question (nothing is deleted yet).
      const preview = await store.cleanup(rule, true);
      if (preview.files === 0) {
        toast(t.storageNothing);
        return;
      }
      setBusy(false);
      const ok = await ask({
        title: old ? t.storageClearOldTitle : t.storageClearSavedTitle,
        body: `${old ? t.storageClearOldBody : t.storageClearSavedBody} ${t.storageFrees(formatBytes(preview.bytes))}`,
        confirm: t.storageClear,
        destructive: true,
      });
      if (!ok) return;
      setBusy(true);
      const report = await store.cleanup(rule, false);
      toast(report.bytes > 0 ? t.storageCleared(formatBytes(report.bytes)) : t.storageNothing);
    } catch {
      toast(t.storageClearFailed);
    } finally {
      setBusy(false);
    }
  };

  const details = usage
    ? [
        t.storageFileCount(usage.received_files + usage.sent_files),
        ...(usage.volume_free !== null ? [t.storageBrowserFree(formatBytes(usage.volume_free))] : []),
      ].join(' · ')
    : '';
  const enabled = usage !== null && !busy;

  return (
    <div class="paper storage">
      <div class="storage-head">
        <Icon name="archive" size={18} />
        <span class="grow t-title-s">
          {usage ? t.storageUsed(formatBytes(usage.total_bytes)) : store.storageUnknown ? t.storageUnknown : ''}
        </span>
        {(busy || (!usage && !store.storageUnknown)) && <Spinner />}
      </div>
      {details && <p class="t-body-s num">{details}</p>}
      <p class="t-body-s">{t.storageExplain}</p>
      <div class="storage-actions">
        <button class="btn btn-outlined" type="button" disabled={!enabled} onClick={() => void clear(true)}>
          {t.storageClearOld}
        </button>
        <button class="btn btn-outlined" type="button" disabled={!enabled} onClick={() => void clear(false)}>
          {t.storageClearSaved}
        </button>
      </div>
    </div>
  );
}

// ------------------------------------------------------------ reset

/** Leaves the user's devices and wipes what this browser keeps, after a clear warning. */
function ResetDevice(): JSX.Element {
  const store = useStore();
  const [busy, setBusy] = useState(false);
  const run = async (): Promise<void> => {
    const ok = await ask({ title: t.resetDeviceTitle, body: t.resetDeviceBody, confirm: t.resetDeviceConfirm, destructive: true });
    if (!ok) return;
    setBusy(true);
    try {
      // The browser's language, not the page's: see defaultDeviceName.
      await store.resetDevice({ device_name: defaultDeviceName(browserLanguage) });
    } catch (e) {
      toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric);
    } finally {
      setBusy(false);
    }
  };
  return (
    <section class="reset-device">
      <button class="btn btn-outlined text-danger" type="button" disabled={busy} onClick={() => void run()}>
        {busy ? <Spinner /> : <Icon name="reset" size={18} />}
        {busy ? t.resettingDevice : t.resetDevice}
      </button>
      <p class="t-body-s">{t.resetDeviceBody}</p>
    </section>
  );
}
