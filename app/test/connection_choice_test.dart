import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/models.dart';
import 'package:ferrybeam/backend/relay_limits.dart';
import 'package:flutter_test/flutter_test.dart';

const _custom = 'https://my.relay.example';

const _base = NodeSettings(
  relayPolicy: RelayPolicy.standard,
  autoDownloadLimit: null,
);

const _rules = [
  SlowFiles.standard,
  SlowFiles.askAbove(1 << 20),
  SlowFiles.unlimited(),
  SlowFiles.never(),
];

void main() {
  test('every combination survives a round trip', () {
    for (final server in ServerMode.values) {
      for (final rule in _rules) {
        final saved = applyConnection(
          _base,
          server: server,
          slowFiles: rule,
          customUrl: _custom,
        );
        final back = connectionOf(saved, const ConnectionPrefs());
        expect(back.server, server, reason: '$server/$rule');
        expect(back.slowFiles, rule, reason: '$server/$rule');
      }
    }
  });

  test('the mapping onto policy, slow-line rule and address', () {
    NodeSettings apply(ServerMode server, SlowFiles rule) => applyConnection(
      _base.copyWith(
        relayUrl: 'https://before.example',
        serverUrl: 'https://my.server.example',
      ),
      server: server,
      slowFiles: rule,
      customUrl: _custom,
    );

    // "Local network only" keeps the relay address, and the slow-line rule
    // holds there too (for Bluetooth).
    final lan = apply(ServerMode.lanOnly, const SlowFiles.never());
    expect(lan.relayPolicy, RelayPolicy.offline);
    expect(lan.slowFiles, const SlowFiles.never());
    expect(lan.relayUrl, 'https://before.example', reason: 'address kept');

    // The official relay is "nothing chosen"; the server address is a
    // separate setting and stays as it was.
    final official = apply(ServerMode.official, SlowFiles.standard);
    expect(official.relayPolicy, RelayPolicy.standard);
    expect(official.relayMode, RelayMode.official);
    expect(official.relayUrl, isNull);
    expect(official.serverUrl, 'https://my.server.example');

    final iroh = apply(ServerMode.irohPublic, const SlowFiles.unlimited());
    expect(iroh.relayMode, RelayMode.irohPublic);
    expect(iroh.relayUrl, isNull);
    expect(iroh.slowFiles, const SlowFiles.unlimited());

    final never = apply(ServerMode.custom, const SlowFiles.never());
    expect(never.relayPolicy, RelayPolicy.standard);
    expect(never.slowFiles, const SlowFiles.never());
    expect(never.relayUrl, _custom);
  });

  test('settings as the core holds them', () {
    ConnectionView read(
      RelayPolicy policy,
      String? url, {
      RelayMode mode = RelayMode.official,
      SlowFiles slowFiles = SlowFiles.standard,
      ConnectionPrefs prefs = const ConnectionPrefs(),
    }) => connectionOf(
      (url == null
              ? _base.copyWith(relayPolicy: policy, relayMode: mode)
              : _base.copyWith(relayPolicy: policy, relayUrl: url))
          .copyWith(slowFiles: slowFiles),
      prefs,
    );

    // Nothing stored is the official relay and "ask above 10 MB".
    final unset = read(RelayPolicy.standard, null);
    expect(unset.server, ServerMode.official);
    expect(unset.relay, RelayMode.official);
    expect(unset.slowFiles, const SlowFiles.askAbove(10 << 20));
    expect(unset.isDefault, isTrue);
    final never = read(
      RelayPolicy.standard,
      null,
      slowFiles: const SlowFiles.never(),
    );
    expect(never.server, ServerMode.official);
    expect(never.isDefault, isFalse);
    // While "never" is selected the slider shows the remembered size.
    expect(never.askAbove, SlowFiles.standard);
    expect(
      read(
        RelayPolicy.standard,
        null,
        slowFiles: const SlowFiles.never(),
        prefs: const ConnectionPrefs(askAbove: SlowFiles.askAbove(50 << 20)),
      ).askAbove,
      const SlowFiles.askAbove(50 << 20),
    );
    expect(read(RelayPolicy.standard, _custom).server, ServerMode.custom);
    final iroh = read(RelayPolicy.standard, null, mode: RelayMode.irohPublic);
    expect(iroh.server, ServerMode.irohPublic);
    expect(iroh.isDefault, isFalse);
    final offline = read(RelayPolicy.offline, _custom);
    expect(offline.server, ServerMode.lanOnly);
    expect(offline.relay, RelayMode.custom, reason: 'address kept');
  });

  test('the slider stops; other sizes snap to the nearest', () {
    expect(slowLimitStops.map((b) => b == null ? null : b >> 20), [
      1,
      5,
      10,
      25,
      50,
      100,
      null,
    ]);
    expect(slowLimitStopIndex(SlowFiles.standard), 2);
    expect(slowLimitStopIndex(const SlowFiles.unlimited()), 6);
    expect(slowLimitStopIndex(const SlowFiles.askAbove(20 << 20)), 3);
    expect(slowLimitStopIndex(const SlowFiles.askAbove(0)), 0);
    expect(slowLimitStopIndex(const SlowFiles.askAbove(1 << 40)), 5);
  });

  test('the slow-line rule decides by size', () {
    expect(SlowFiles.standard.within(10 << 20), isTrue);
    expect(SlowFiles.standard.within((10 << 20) + 1), isFalse);
    expect(const SlowFiles.unlimited().within(1 << 40), isTrue);
    expect(const SlowFiles.never().within(1), isFalse);
  });

  test('prefs survive JSON', () {
    for (final rule in const [
      SlowFiles.askAbove(25 << 20),
      SlowFiles.unlimited(),
    ]) {
      final back = ConnectionPrefs.fromJson(
        ConnectionPrefs(askAbove: rule).toJson(),
      );
      expect(back.askAbove, rule);
    }
    expect(ConnectionPrefs.fromJson(const {}).askAbove, isNull);
  });

  test('the build cap applies to shared relays only', () {
    const limit = BuildRelayFileLimit();
    expect(limit.maxBytes(ServerMode.official), 100 << 20);
    expect(limit.maxBytes(ServerMode.irohPublic), 100 << 20);
    expect(limit.maxBytes(ServerMode.custom), isNull);
  });
}
