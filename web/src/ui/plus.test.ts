import { describe, expect, it } from 'vitest';
import { BackendError } from '../backend/backend';
import { stringsFor, t, type Language } from '../i18n';
import { activeRows, redeemErrorText } from './Plus';

describe('a code that could not be redeemed', () => {
  it('says whether the code or the connection is the reason', () => {
    expect(redeemErrorText(new BackendError('invalid_code', ''))).toBe(t.plusCodeInvalid);
    expect(redeemErrorText(new BackendError('network', ''))).toBe(t.plusCodeFailed);
    expect(redeemErrorText(new Error('bug'))).toBe(t.errGeneric);
  });
});

describe('what an active plan lists', () => {
  it('names the file size only when the plan sets one', () => {
    const expires_at_ms = Date.now() + 1000;
    expect(activeRows({ expires_at_ms, relay_file_cap: 1 << 30 })).toContain(t.plusFilesUpTo('1 GB'));
    expect(activeRows({ expires_at_ms, relay_file_cap: null })).toContain(t.plusLarger);
  });
});

describe('files too large for the web version', () => {
  it('names the limit that applies, in every language', () => {
    for (const language of ['zh', 'zh-Hant', 'en', 'ja'] as Language[]) {
      const s = stringsFor(language);
      expect(s.fileTooLargeForWeb('1 GB')).toContain('1 GB');
      expect(s.sendTooLargeForWeb('1 GB', 'film.mov')).toMatch(/1 GB.*film\.mov|film\.mov.*1 GB/);
    }
  });
});
