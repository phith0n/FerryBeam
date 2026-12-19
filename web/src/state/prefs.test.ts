import { afterEach, describe, expect, it } from 'vitest';
import { browserLanguage, lang, locale, setLanguage, t } from '../i18n';
import {
  DEFAULT_PREFS,
  PREF_KEYS,
  Preferences,
  applyToPage,
  languageOf,
  readPrefs,
  writePref,
  type PrefStorage,
  type Prefs,
} from './prefs';

/** An in-memory `localStorage`. */
function memory(initial: Record<string, string> = {}): PrefStorage & { data: Map<string, string> } {
  const data = new Map(Object.entries(initial));
  return {
    data,
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
  };
}

/** Storage the browser refuses (private window, blocked site data). */
const refusing: PrefStorage = {
  getItem: () => {
    throw new Error('SecurityError');
  },
  setItem: () => {
    throw new Error('QuotaExceededError');
  },
  removeItem: () => {
    throw new Error('SecurityError');
  },
};

describe('preferences', () => {
  afterEach(() => setLanguage(browserLanguage));

  it('are the defaults when nothing is kept', () => {
    expect(readPrefs(() => memory())).toEqual(DEFAULT_PREFS);
    expect(DEFAULT_PREFS).toEqual({ theme: 'system', language: 'system', enterSends: true });
  });

  it('are the defaults without localStorage, or when reading it fails', () => {
    expect(readPrefs(() => null)).toEqual(DEFAULT_PREFS);
    expect(readPrefs(() => undefined)).toEqual(DEFAULT_PREFS);
    expect(
      readPrefs(() => {
        throw new Error('SecurityError: access denied');
      }),
    ).toEqual(DEFAULT_PREFS);
    expect(readPrefs(() => refusing)).toEqual(DEFAULT_PREFS);
  });

  it('read what was kept', () => {
    const kept = memory({ [PREF_KEYS.theme]: 'dark', [PREF_KEYS.language]: 'zh', [PREF_KEYS.enterSends]: 'off' });
    expect(readPrefs(() => kept)).toEqual({ theme: 'dark', language: 'zh', enterSends: false });
    for (const language of ['en', 'ja', 'zh-Hant'] as const) {
      expect(readPrefs(() => memory({ [PREF_KEYS.language]: language })).language).toBe(language);
    }
  });

  it('ignore values they do not know', () => {
    const kept = memory({ [PREF_KEYS.theme]: 'purple', [PREF_KEYS.language]: 'fr', [PREF_KEYS.enterSends]: 'maybe' });
    expect(readPrefs(() => kept)).toEqual(DEFAULT_PREFS);
  });

  it('keep a default as no key at all', () => {
    const s = memory();
    expect(writePref(() => s, 'theme', 'light')).toBe(true);
    expect(writePref(() => s, 'enterSends', false)).toBe(true);
    expect(Object.fromEntries(s.data)).toEqual({ [PREF_KEYS.theme]: 'light', [PREF_KEYS.enterSends]: 'off' });
    writePref(() => s, 'theme', 'system');
    writePref(() => s, 'enterSends', true);
    expect(s.data.size).toBe(0);
  });

  it('report a write the browser refuses, without throwing', () => {
    expect(writePref(() => refusing, 'theme', 'dark')).toBe(false);
    expect(writePref(() => null, 'theme', 'dark')).toBe(false);
  });

  it('take effect at once and tell subscribers, also when they cannot be kept', () => {
    const applied: Prefs[] = [];
    const p = new Preferences(() => refusing, (v) => applied.push(v));
    let told = 0;
    p.subscribe(() => told++);
    p.set('enterSends', false);
    p.set('enterSends', false); // no change: nothing happens
    expect(p.current.enterSends).toBe(false);
    expect(told).toBe(1);
    expect(applied).toEqual([{ ...DEFAULT_PREFS, enterSends: false }]);
  });

  it('survive a new page load', () => {
    const s = memory();
    new Preferences(() => s).set('language', 'en');
    expect(new Preferences(() => s).current.language).toBe('en');
    new Preferences(() => s).set('language', 'ja');
    expect(s.data.get(PREF_KEYS.language)).toBe('ja');
    expect(new Preferences(() => s).current.language).toBe('ja');
    new Preferences(() => s).set('language', 'zh-Hant');
    expect(s.data.get(PREF_KEYS.language)).toBe('zh-Hant');
    expect(new Preferences(() => s).current.language).toBe('zh-Hant');
  });

  it('switch the language of every string', () => {
    applyToPage({ ...DEFAULT_PREFS, language: 'zh' });
    expect(lang).toBe('zh');
    expect(t.navSettings).toBe('设置');
    expect(locale).toBe('zh-CN');
    applyToPage({ ...DEFAULT_PREFS, language: 'en' });
    expect(t.navSettings).toBe('Settings');
    expect(locale).toBeUndefined();
    applyToPage({ ...DEFAULT_PREFS, language: 'ja' });
    expect(lang).toBe('ja');
    expect(t.navSettings).toBe('設定');
    expect(t.lang).toBe('ja');
    expect(locale).toBe('ja-JP');
    applyToPage({ ...DEFAULT_PREFS, language: 'zh-Hant' });
    expect(lang).toBe('zh-Hant');
    expect(t.navSettings).toBe('設定');
    expect(t.navDevices).toBe('裝置');
    expect(t.lang).toBe('zh-Hant');
    expect(locale).toBe('zh-TW');
    applyToPage({ ...DEFAULT_PREFS, language: 'zh' });
    expect(t.navDevices).toBe('设备');
    expect(t.lang).toBe('zh-CN');
    applyToPage(DEFAULT_PREFS);
    expect(lang).toBe(browserLanguage);
    expect(languageOf('system')).toBe(browserLanguage);
    expect(languageOf('zh')).toBe('zh');
    expect(languageOf('zh-Hant')).toBe('zh-Hant');
    expect(languageOf('ja')).toBe('ja');
  });
});
