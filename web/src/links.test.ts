import { describe, expect, it } from 'vitest';
import { findLinks } from './links';

/** What findLinks finds: the linked part, and what it opens when that differs. */
function found(text: string): string[] {
  return findLinks(text).map((l) => {
    const shown = text.slice(l.start, l.end);
    return shown === l.url ? l.url : `${shown} -> ${l.url}`;
  });
}

// app/test/links_test.dart holds the same cases.
describe('findLinks', () => {
  it('finds web addresses, without what follows them', () => {
    expect(found('no address here, not even example.com')).toEqual([]);
    expect(found('https://example.com')).toEqual(['https://example.com']);
    expect(found('see http://192.168.1.1:8080/admin now')).toEqual(['http://192.168.1.1:8080/admin']);
    expect(found('HTTPS://Example.com/A')).toEqual(['HTTPS://Example.com/A']);
    expect(found('www.example.com/x')).toEqual(['www.example.com/x -> https://www.example.com/x']);
    // The sentence's punctuation and brackets are not the address's.
    expect(found('Is it https://example.com/a?b=1&c=2#top? Yes.')).toEqual(['https://example.com/a?b=1&c=2#top']);
    expect(found('(see https://example.com/a).')).toEqual(['https://example.com/a']);
    expect(found('https://en.wikipedia.org/wiki/Beam_(nautical), then')).toEqual([
      'https://en.wikipedia.org/wiki/Beam_(nautical)',
    ]);
    expect(found('"https://example.com/a" <https://example.com/b>')).toEqual([
      'https://example.com/a',
      'https://example.com/b',
    ]);
    // Text written without spaces ends an address.
    expect(found('看https://example.com/a这个，还有www.example.com。')).toEqual([
      'https://example.com/a',
      'www.example.com -> https://www.example.com',
    ]);
    expect(found('a\nhttps://example.com/1\nhttps://example.com/2')).toEqual([
      'https://example.com/1',
      'https://example.com/2',
    ]);
  });

  it('leaves everything that is not a web address alone', () => {
    expect(
      found(
        'https:// http:/// file:///etc/passwd javascript:alert(1) ' +
          'ftp://www.example.com me@www.example.com xhttp://example.com ' +
          'https://user@example.com/ www.',
      ),
    ).toEqual([]);
  });
});
