import { describe, expect, it } from 'vitest';
import { formatEta } from './format';
import { startFailureText, t } from './i18n';

describe('wording', () => {
  it('puts no "about" in front of a complete time phrase', () => {
    const mb = 1024 * 1024;
    for (const seconds of [10, 90, 20 * 60, 3 * 3600]) {
      const question = t.fileSlowQuestion(formatEta(seconds * mb, mb));
      expect(question).not.toMatch(/about (less|a long|about)/);
    }
    expect(t.fileSlowQuestion(formatEta(10 * mb, mb))).toContain('less than a minute');
    expect(t.fileSlowQuestion(formatEta(20 * 60 * mb, mb))).toContain('about 20 minutes');
  });

  it('says only "couldn\'t start" when the core did not load', () => {
    expect(startFailureText('io')).toBeNull();
    expect(startFailureText('storage')).toBe(t.errStorage);
  });
});
