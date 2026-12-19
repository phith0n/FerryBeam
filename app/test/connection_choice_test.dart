import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/models.dart';
import 'package:ferrybeam/backend/relay_choice.dart';
import 'package:ferrybeam/backend/relay_limits.dart';
import 'package:flutter_test/flutter_test.dart';

const _official = 'https://relay.ferrybeam.app';
const _server = 'https://api.ferrybeam.app';
const _custom = 'https://my.relay.example';

const _base = NodeSettings(
  relayPolicy: RelayPolicy.standard,
  autoDownloadLimit: null,
);

void main() {
  for (final official in ['', _official]) {
    test('every combination survives a round trip '
        '(official relay ${official.isEmpty ? 'not ' : ''}built in)', () {
      for (final server in ServerMode.values) {
        if (server == ServerMode.official && official.isEmpty) continue;
        for (final rule in SlowLineRule.values) {
          final saved = applyConnection(
            _base,
            server: server,
            rule: rule,
            customUrl: _custom,
            official: official,
            officialServer: _server,
          );
          final back = connectionOf(saved, prefsFor(rule), official: official);
          expect(back.server, server, reason: '$server/$rule');
          expect(back.rule, rule, reason: '$server/$rule');
        }
      }
    });
  }

  test('the mapping onto policy and address', () {
    NodeSettings apply(
      ServerMode server,
      SlowLineRule rule, {
      String official = _official,
    }) => applyConnection(
      _base.copyWith(relayUrl: 'https://before.example'),
      server: server,
      rule: rule,
      customUrl: _custom,
      official: official,
      officialServer: _server,
    );

    final lan = apply(ServerMode.lanOnly, SlowLineRule.directOnly);
    expect(lan.relayPolicy, RelayPolicy.offline);
    expect(lan.relayUrl, 'https://before.example', reason: 'address kept');

    // Automatic: nothing chosen, the same with or without an official relay
    // in the build; the server address is left alone.
    for (final official in ['', _official]) {
      final auto = applyConnection(
        _base.copyWith(relayUrl: 'https://before.example', serverUrl: _server),
        server: ServerMode.auto,
        rule: SlowLineRule.auto,
        official: official,
        officialServer: _server,
      );
      expect(auto.relayPolicy, RelayPolicy.standard);
      expect(auto.relayMode, RelayMode.automatic);
      expect(auto.relayUrl, isNull);
      expect(auto.serverUrl, _server);
    }

    final official = apply(ServerMode.official, SlowLineRule.auto);
    expect(official.relayMode, RelayMode.custom);
    expect(official.relayUrl, _official);
    expect(official.serverUrl, _server);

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
      RelayMode mode = RelayMode.automatic,
      ConnectionPrefs prefs = const ConnectionPrefs(),
      String official = '',
    }) => connectionOf(
      url == null
          ? _base.copyWith(relayPolicy: policy, relayMode: mode)
          : _base.copyWith(relayPolicy: policy, relayUrl: url),
      prefs,
      official: official,
    );

    expect(read(RelayPolicy.standard, null).isDefault, isTrue);
    expect(read(RelayPolicy.directOnly, null).rule, SlowLineRule.directOnly);
    expect(read(RelayPolicy.directOnly, null).server, ServerMode.auto);
    expect(read(RelayPolicy.standard, _custom).server, ServerMode.custom);
    final offline = read(RelayPolicy.offline, _custom);
    expect(offline.server, ServerMode.lanOnly);
    expect(offline.relay, RelayChoice.custom, reason: 'address kept');
    expect(offline.rule, SlowLineRule.auto);
    expect(
      read(
        RelayPolicy.offline,
        null,
        prefs: const ConnectionPrefs(rule: SlowLineRule.askLarge),
      ).rule,
      SlowLineRule.askLarge,
    );
    // Unset is "automatic" whether or not the build names a relay.
    final auto = read(RelayPolicy.standard, null, official: _official);
    expect(auto.server, ServerMode.auto);
    expect(auto.relay, RelayChoice.irohPublic);
    expect(read(RelayPolicy.standard, null).server, ServerMode.auto);
    // An explicit iroh choice is told apart from "automatic".
    for (final official in ['', _official]) {
      final iroh = read(
        RelayPolicy.standard,
        null,
        mode: RelayMode.irohPublic,
        official: official,
      );
      expect(iroh.server, ServerMode.irohPublic);
      expect(iroh.relay, RelayChoice.irohPublic);
    }
    expect(
      read(RelayPolicy.standard, _official, official: _official).server,
      ServerMode.official,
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
    expect(limit.maxBytes(ServerMode.auto), 100 << 20);
    expect(limit.maxBytes(ServerMode.official), 100 << 20);
    expect(limit.maxBytes(ServerMode.irohPublic), 100 << 20);
    expect(limit.maxBytes(ServerMode.custom), isNull);
  });
}
