import { describe, expect, it } from 'vitest';
import { pickLanguage } from './i18n';
import {
  fileKind,
  imageType,
  isKeptPdf,
  safeDownloadName,
  setHeifDecodes,
  showsAsPicture,
  splitByWebLimit,
  WEB_MAX_FILE_BYTES,
  withoutBidiControls,
} from './format';
import { visibleTicketPart } from './ui/pairing-code';
import type { FileItem } from './backend/backend';

describe('format', () => {
  it('shows only common picture types, decided by name', () => {
    expect(imageType('a.JPG')).toBe('image/jpeg');
    expect(imageType('a.png')).toBe('image/png');
    expect(imageType('a.svg')).toBeNull();
    expect(imageType('a.html')).toBeNull();
    expect(imageType('photo.png.html')).toBeNull();
    expect(fileKind('x.svg', 'image/svg+xml')).toBe('file');
    const base = { kind: 'file', name: 'a.png', size: 10, state: 'done' } as FileItem;
    expect(showsAsPicture(base)).toBe(true);
    expect(showsAsPicture({ ...base, state: 'downloading' })).toBe(false);
    expect(showsAsPicture({ ...base, size: 60 * 1024 * 1024 })).toBe(false);
  });

  it('shows HEIC and HEIF only in a browser that decodes them', () => {
    const heic = { kind: 'file', name: 'IMG_0001.HEIC', size: 10, state: 'done' } as FileItem;
    expect(imageType('a.avif')).toBe('image/avif');
    expect(showsAsPicture(heic)).toBe(false);
    expect(fileKind(heic.name, '')).toBe('image');
    setHeifDecodes(true);
    try {
      expect(imageType(heic.name)).toBe('image/heic');
      expect(imageType('a.heif')).toBe('image/heif');
      expect(showsAsPicture(heic)).toBe(true);
    } finally {
      setHeifDecodes(false);
    }
  });

  it('keeps files over the web limit out of the send box', () => {
    const small = { name: 'a.txt', size: 10 };
    const atLimit = { name: 'b.bin', size: WEB_MAX_FILE_BYTES };
    const over = { name: 'c.mov', size: WEB_MAX_FILE_BYTES + 1 };
    expect(splitByWebLimit([small, over, atLimit], WEB_MAX_FILE_BYTES)).toEqual({ ok: [small, atLimit], tooLarge: [over] });
    expect(splitByWebLimit([], WEB_MAX_FILE_BYTES)).toEqual({ ok: [], tooLarge: [] });
  });

  it('opens only kept files named .pdf as PDFs, whatever type was claimed', () => {
    const pdf = { kind: 'file', name: 'Report.PDF', mime: 'text/html', size: 10, state: 'done' } as FileItem;
    expect(isKeptPdf(pdf)).toBe(true);
    expect(isKeptPdf({ ...pdf, state: 'local' })).toBe(true);
    expect(isKeptPdf({ ...pdf, state: 'remote' })).toBe(false);
    expect(isKeptPdf({ ...pdf, name: 'report.pdf.html', mime: 'application/pdf' })).toBe(false);
  });

  it('makes download names safe', () => {
    expect(safeDownloadName('../../etc/passwd')).toBe('_.._etc_passwd');
    expect(safeDownloadName('report‮fdp.exe')).toBe('reportfdp.exe');
    expect(safeDownloadName('  .hidden')).toBe('hidden');
    expect(safeDownloadName('\u0000')).toBe('file');
    expect(withoutBidiControls('a⁦b‏c')).toBe('abc');
  });

  it('never shows the secret end of a pairing code', () => {
    const ticket = `ferrybeam:pair:${'x'.repeat(200)}`;
    const shown = visibleTicketPart(ticket);
    expect(shown).toBe(`ferrybeam:pair:${'x'.repeat(16)}`);
    expect(visibleTicketPart(`ferrybeam:pair:${'x'.repeat(40)}`)).toBe('ferrybeam:pair:');
    expect(visibleTicketPart('nonsense')).toBe('');
  });

  it('picks Chinese, English or Japanese from the browser languages', () => {
    expect(pickLanguage(['zh-CN', 'en'])).toBe('zh');
    expect(pickLanguage(['en-GB', 'zh-CN'])).toBe('en');
    expect(pickLanguage(['de-DE', 'zh'])).toBe('zh');
    expect(pickLanguage(['fr'])).toBe('en');
    expect(pickLanguage(['ja-JP', 'en'])).toBe('ja');
    expect(pickLanguage(['ja'])).toBe('ja');
    expect(pickLanguage(['en-US', 'ja'])).toBe('en');
    expect(pickLanguage(['zh-CN', 'ja'])).toBe('zh');
    expect(pickLanguage(['ko-KR', 'ja-JP', 'zh'])).toBe('ja');
  });

  it('tells Traditional from Simplified Chinese', () => {
    for (const tag of ['zh-TW', 'zh-HK', 'zh-MO', 'zh-Hant', 'zh-Hant-HK', 'zh-Hant-CN', 'ZH-tw']) {
      expect(pickLanguage([tag]), tag).toBe('zh-Hant');
    }
    for (const tag of ['zh-CN', 'zh-SG', 'zh', 'zh-Hans', 'zh-Hans-TW', 'zh-Hans-HK']) {
      expect(pickLanguage([tag]), tag).toBe('zh');
    }
    expect(pickLanguage(['zh-TW', 'en'])).toBe('zh-Hant');
    expect(pickLanguage(['en-US', 'zh-TW'])).toBe('en');
    expect(pickLanguage(['ko-KR', 'zh-HK', 'zh-CN'])).toBe('zh-Hant');
    expect(pickLanguage(['zh-CN', 'zh-TW'])).toBe('zh');
  });
});
