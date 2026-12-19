// Conveniences of this browser, not of the device: theme, language, and what
// Enter does in the send box. Kept in `localStorage`; the page works the same
// without it (private windows, blocked site data), with the defaults. A
// default is never stored: a key is there only while a choice differs from it.

import { browserLanguage, setLanguage, type Language } from '../i18n';

export type ThemeChoice = 'system' | 'light' | 'dark';
export type LanguageChoice = 'system' | Language;

export interface Prefs {
  theme: ThemeChoice;
  language: LanguageChoice;
  /** Enter sends (Shift+Enter: new line). Off: Enter is a new line, Ctrl/⌘+Enter sends. */
  enterSends: boolean;
}

export const DEFAULT_PREFS: Readonly<Prefs> = { theme: 'system', language: 'system', enterSends: true };

export const PREF_KEYS = {
  theme: 'fb.theme',
  language: 'fb.language',
  enterSends: 'fb.enterSends',
} as const;

/** The part of `Storage` the preferences use. */
export interface PrefStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

const THEMES: readonly ThemeChoice[] = ['system', 'light', 'dark'];
const LANGUAGES: readonly LanguageChoice[] = ['system', 'zh', 'zh-Hant', 'en', 'ja'];

function oneOf<T extends string>(value: string | null, allowed: readonly T[], fallback: T): T {
  return allowed.includes(value as T) ? (value as T) : fallback;
}

/** What the browser keeps, with the default for anything missing, unreadable or unknown. */
export function readPrefs(storage: () => PrefStorage | null | undefined): Prefs {
  let s: PrefStorage | null | undefined;
  try {
    s = storage();
  } catch {
    s = null;
  }
  const get = (key: string): string | null => {
    try {
      return s?.getItem(key) ?? null;
    } catch {
      return null;
    }
  };
  return {
    theme: oneOf(get(PREF_KEYS.theme), THEMES, DEFAULT_PREFS.theme),
    language: oneOf(get(PREF_KEYS.language), LANGUAGES, DEFAULT_PREFS.language),
    enterSends: get(PREF_KEYS.enterSends) !== 'off',
  };
}

/** Stores one choice (the default as no key). False when the browser would not keep it. */
export function writePref<K extends keyof Prefs>(
  storage: () => PrefStorage | null | undefined,
  key: K,
  value: Prefs[K],
): boolean {
  try {
    const s = storage();
    if (!s) return false;
    const name = PREF_KEYS[key];
    if (value === DEFAULT_PREFS[key]) s.removeItem(name);
    else s.setItem(name, key === 'enterSends' ? 'off' : String(value));
    return true;
  } catch {
    return false;
  }
}

/** The language a choice shows. */
export function languageOf(choice: LanguageChoice): Language {
  return choice === 'system' ? browserLanguage : choice;
}

/**
 * The preferences of this browser. A change takes effect at once (`apply`)
 * and is kept for next time when the browser allows it; when it does not,
 * it still holds for this page load.
 */
export class Preferences {
  private value: Prefs;
  private listeners = new Set<() => void>();

  constructor(
    private readonly storage: () => PrefStorage | null | undefined,
    private readonly applyTo: (prefs: Prefs) => void = () => {},
  ) {
    this.value = readPrefs(storage);
  }

  get current(): Prefs {
    return this.value;
  }

  set<K extends keyof Prefs>(key: K, value: Prefs[K]): void {
    if (this.value[key] === value) return;
    this.value = { ...this.value, [key]: value };
    writePref(this.storage, key, value);
    this.apply();
    for (const l of [...this.listeners]) l();
  }

  /** Puts the current choices into effect (also once at start, before the first render). */
  apply(): void {
    this.applyTo(this.value);
  }

  subscribe(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }
}

/** Theme on `<html data-theme>` (none: the system's), language for every string. */
export function applyToPage(prefs: Prefs): void {
  if (typeof document !== 'undefined') {
    const root = document.documentElement;
    if (prefs.theme === 'system') delete root.dataset.theme;
    else root.dataset.theme = prefs.theme;
  }
  setLanguage(languageOf(prefs.language));
}

/** This page's preferences. */
export const prefs = new Preferences(() => (typeof localStorage === 'undefined' ? null : localStorage), applyToPage);
