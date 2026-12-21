import { describe, expect, it } from 'vitest';
import { persistentStorageRequester, type PersistStorage } from './env';

function stub(persisted: boolean) {
  const calls = { persisted: 0, persist: 0 };
  const storage: PersistStorage = {
    persisted: async () => {
      calls.persisted++;
      return persisted;
    },
    persist: async () => {
      calls.persist++;
      return true;
    },
  };
  return { storage, calls };
}

describe('persistent storage', () => {
  it('is never asked for before pairing', async () => {
    const { storage, calls } = stub(false);
    const ask = persistentStorageRequester(() => storage);
    await ask(false);
    await ask(false);
    expect(calls).toEqual({ persisted: 0, persist: 0 });
  });

  it('is asked for once per page load once paired', async () => {
    const { storage, calls } = stub(false);
    const ask = persistentStorageRequester(() => storage);
    await ask(false);
    await ask(true);
    await ask(true);
    await ask(false);
    await ask(true);
    expect(calls).toEqual({ persisted: 1, persist: 1 });
  });

  it('is not asked for when the browser already keeps the data', async () => {
    const { storage, calls } = stub(true);
    const ask = persistentStorageRequester(() => storage);
    await ask(true);
    expect(calls).toEqual({ persisted: 1, persist: 0 });
  });

  it('ignores a browser without it, or one that fails', async () => {
    await expect(persistentStorageRequester(() => undefined)(true)).resolves.toBeUndefined();
    const failing: PersistStorage = {
      persisted: () => Promise.reject(new Error('private window')),
      persist: () => Promise.reject(new Error('no')),
    };
    await expect(persistentStorageRequester(() => failing)(true)).resolves.toBeUndefined();
  });
});
