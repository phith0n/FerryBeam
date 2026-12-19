import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/ui/timeline/links.dart';
import 'package:flutter_test/flutter_test.dart';

/// What [findLinks] finds in [text]: the linked part, and what it opens
/// when that differs.
List<String> _found(String text) => [
  for (final l in findLinks(text))
    text.substring(l.start, l.end) == l.url
        ? l.url
        : '${text.substring(l.start, l.end)} -> ${l.url}',
];

void main() {
  // web/src/links.test.ts holds the same cases.
  test('findLinks: web addresses, without what follows them', () {
    expect(_found('no address here, not even example.com'), isEmpty);
    expect(_found('https://example.com'), ['https://example.com']);
    expect(_found('see http://192.168.1.1:8080/admin now'), [
      'http://192.168.1.1:8080/admin',
    ]);
    expect(_found('HTTPS://Example.com/A'), ['HTTPS://Example.com/A']);
    expect(_found('www.example.com/x'), [
      'www.example.com/x -> https://www.example.com/x',
    ]);
    // The sentence's punctuation and brackets are not the address's.
    expect(_found('Is it https://example.com/a?b=1&c=2#top? Yes.'), [
      'https://example.com/a?b=1&c=2#top',
    ]);
    expect(_found('(see https://example.com/a).'), ['https://example.com/a']);
    expect(_found('https://en.wikipedia.org/wiki/Beam_(nautical), then'), [
      'https://en.wikipedia.org/wiki/Beam_(nautical)',
    ]);
    expect(_found('"https://example.com/a" <https://example.com/b>'), [
      'https://example.com/a',
      'https://example.com/b',
    ]);
    // Text written without spaces ends an address.
    expect(_found('看https://example.com/a这个，还有www.example.com。'), [
      'https://example.com/a',
      'www.example.com -> https://www.example.com',
    ]);
    expect(_found('a\nhttps://example.com/1\nhttps://example.com/2'), [
      'https://example.com/1',
      'https://example.com/2',
    ]);
    // Not web addresses.
    expect(
      _found(
        'https:// http:/// file:///etc/passwd javascript:alert(1) '
        'ftp://www.example.com me@www.example.com xhttp://example.com '
        'https://user@example.com/ www.',
      ),
      isEmpty,
    );
  });

  test('openLink takes http and https addresses only', () async {
    final platform = NoopPlatformServices();
    for (final bad in [
      'file:///C:/Windows/System32/calc.exe',
      'javascript:alert(1)',
      'https://user@example.com/',
      'example.com',
      '',
    ]) {
      await expectLater(platform.openLink(bad), throwsArgumentError);
    }
    await platform.openLink('http://192.168.1.1/');
    await platform.openLink('https://example.com/a');
    expect(platform.openedLinks, [
      'http://192.168.1.1/',
      'https://example.com/a',
    ]);
  });
}
