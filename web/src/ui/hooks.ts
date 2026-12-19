import { createContext } from 'preact';
import { useContext, useEffect, useState } from 'preact/hooks';
import { prefs, type Prefs } from '../state/prefs';
import type { AppStore } from '../state/store';

export const StoreContext = createContext<AppStore | null>(null);

/** The store, re-rendering the caller whenever it changes. */
export function useStore(): AppStore {
  const store = useContext(StoreContext);
  if (!store) throw new Error('no store');
  const [, setVersion] = useState(0);
  useEffect(() => {
    const unsubscribe = store.subscribe(() => setVersion((n) => n + 1));
    // The store may have changed between this render and now (effects run
    // after paint, later still in a tab that is not shown): render once more.
    setVersion((n) => n + 1);
    return unsubscribe;
  }, [store]);
  return store;
}

/** Whether a media query matches, following its changes. */
function useMedia(query: string): boolean {
  const [matches, setMatches] = useState(() => matchMedia(query).matches);
  useEffect(() => {
    const q = matchMedia(query);
    const on = (): void => setMatches(q.matches);
    on();
    q.addEventListener('change', on);
    return () => q.removeEventListener('change', on);
  }, [query]);
  return matches;
}

/** Wide window: side rail and list beside the conversation (the app's 760 px breakpoint). */
export function useWide(): boolean {
  return useMedia('(min-width: 760px)');
}

/**
 * A mouse or trackpad is attached, so a hardware keyboard is the norm
 * (computers; not phones and tablets used by touch alone).
 */
export function useKeyboardNorm(): boolean {
  return useMedia('(any-pointer: fine)');
}

/** This browser's preferences, re-rendering the caller when one changes. */
export function usePrefs(): Prefs {
  const [, setVersion] = useState(0);
  useEffect(() => prefs.subscribe(() => setVersion((n) => n + 1)), []);
  return prefs.current;
}

/** Re-renders every `ms` while `active` (relative times, countdowns). */
export function useTick(ms: number, active = true): void {
  const [, setVersion] = useState(0);
  useEffect(() => {
    if (!active) return;
    const id = setInterval(() => setVersion((n) => n + 1), ms);
    return () => clearInterval(id);
  }, [ms, active]);
}
