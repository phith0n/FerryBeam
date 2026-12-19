import { createContext } from 'preact';
import { useContext, useEffect, useState } from 'preact/hooks';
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

const WIDE = '(min-width: 760px)';

/** Wide window: side rail and list beside the conversation (the app's 760 px breakpoint). */
export function useWide(): boolean {
  const [wide, setWide] = useState(() => matchMedia(WIDE).matches);
  useEffect(() => {
    const q = matchMedia(WIDE);
    const on = (): void => setWide(q.matches);
    q.addEventListener('change', on);
    return () => q.removeEventListener('change', on);
  }, []);
  return wide;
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
