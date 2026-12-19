import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/models.dart';
import 'package:ferrybeam/backend/relay_limits.dart';
import 'package:flutter_test/flutter_test.dart';

const _custom = 'https://my.relay.example';

const _base = NodeSettings(
  relayPolicy: RelayPolicy.standard,
  autoDownloadLimit: null,
);

void main() {
  test('every combination survives a round trip', () {
    for (final server in ServerMode.values) {
      for (final rule in SlowLineRule.values) {
        final saved = applyConnection(
          _base,
          server: server,
          rule: rule,
          customUrl: _custom,
        );
        final back = connectionOf(saved, prefsFor(rule));
        expect(back.server, server, reason: '$server/$rule');
        expect(back.rule, rule, reason: '$server/$rule');
      }
    }
  });

  test('the mapping onto policy and address', () {
    NodeSettings apply(ServerMode server, SlowLineRule rule) => applyConnection(
      _base.copyWith(
        relayUrl: 'https://before.example',
        serverUrl: 'https://my.server.example',
      ),
      server: server,
      rule: rule,
      customUrl: _custom,
    );

    final lan = apply(ServerMode.lanOnly, SlowLineRule.directOnly);
    expect(lan.relayPolicy, RelayPolicy.offline);
    expect(lan.relayUrl, 'https://before.example', reason: 'address kept');

    // The official relay is "nothing chosen"; the server address is a
    // separate setting and stays as it was.
    final official = apply(ServerMode.official, SlowLineRule.auto);
    expect(official.relayPolicy, RelayPolicy.standard);
    expect(official.relayMode, RelayMode.official);
    expect(official.relayUrl, isNull);
    expect(official.serverUrl, 'https://my.server.example');

    final iroh = apply(ServerMode.irohPublic, SlowLineRule.auto);
    expect(iroh.relayMode, RelayMode.irohPublic);
    expect(iroh.relayUrl, isNull);

    // "Ask me" and "automatic" are both the core's default policy.
    expect(
      apply(ServerMode.irohPublic, SlowLineRule.askLarge).relayPolicy,
      RelayPolicy.standard,
    );
    final never = apply(ServerMode.custom, SlowLineRule.directOnly);
    expect(never.relayPolicy, RelayPolicy.directOnly);
    expect(never.relayUrl, _custom);
  });

  test('settings as the core holds them', () {
    ConnectionView read(
      RelayPolicy policy,
      String? url, {
      RelayMode mode = RelayMode.official,
      ConnectionPrefs prefs = const ConnectionPrefs(),
    }) => connectionOf(
      url == null
          ? _base.copyWith(relayPolicy: policy, relayMode: mode)
          : _base.copyWith(relayPolicy: policy, relayUrl: url),
      prefs,
    );

    // Nothing stored is the official relay, and that is the default.
    final unset = read(RelayPolicy.standard, null);
    expect(unset.server, ServerMode.official);
    expect(unset.relay, RelayMode.official);
    expect(unset.isDefault, isTrue);
    expect(read(RelayPolicy.directOnly, null).rule, SlowLineRule.directOnly);
    expect(read(RelayPolicy.directOnly, null).server, ServerMode.official);
    expect(read(RelayPolicy.directOnly, null).isDefault, isFalse);
    expect(read(RelayPolicy.standard, _custom).server, ServerMode.custom);
    final iroh = read(RelayPolicy.standard, null, mode: RelayMode.irohPublic);
    expect(iroh.server, ServerMode.irohPublic);
    expect(iroh.isDefault, isFalse);
    final offline = read(RelayPolicy.offline, _custom);
    expect(offline.server, ServerMode.lanOnly);
    expect(offline.relay, RelayMode.custom, reason: 'address kept');
    expect(offline.rule, SlowLineRule.auto);
    expect(
      read(
        RelayPolicy.offline,
        null,
        prefs: const ConnectionPrefs(rule: SlowLineRule.askLarge),
      ).rule,
      SlowLineRule.askLarge,
    );
  });

  test('prefs survive JSON', () {
    const prefs = ConnectionPrefs(rule: SlowLineRule.directOnly);
    final back = ConnectionPrefs.fromJson(prefs.toJson());
    expect(back.rule, SlowLineRule.directOnly);
    expect(ConnectionPrefs.fromJson(const {}).rule, isNull);
  });

  test('the build limit applies to shared relays only', () {
    const limit = BuildRelayFileLimit();
    expect(limit.maxBytes(ServerMode.official), 100 << 20);
    expect(limit.maxBytes(ServerMode.irohPublic), 100 << 20);
    expect(limit.maxBytes(ServerMode.custom), isNull);
  });
}
