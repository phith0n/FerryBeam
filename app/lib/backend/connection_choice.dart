/// The advanced connection settings and how they map onto the core's
/// settings (relay policy, relay setting). The core has three policies
/// (`default` / `direct_only` / `offline`) and a relay setting (official =
/// nothing stored, `iroh_public`, or one custom address). What the core
/// cannot hold ("automatic" versus "ask me" for slow files, which are both
/// the `default` policy) lives in [ConnectionPrefs], kept by the app.
///
/// | Server (UI)          | Slow-line files (UI) | core policy   | relay setting                |
/// |----------------------|----------------------|---------------|------------------------------|
/// | official (default)   | automatic            | `default`     | official (nothing stored)    |
/// | any                  | ask me               | `default`     | (as for the server)          |
/// | iroh public          | …                    | …             | `iroh_public`                |
/// | custom               | …                    | …             | custom: the user's address   |
/// | any                  | direct only          | `direct_only` | (as for the server)          |
/// | local network only   | (remembered)         | `offline`     | kept as it was               |
///
/// Whatever is selected is used; nothing falls back to another choice.
/// "Automatic" for slow-line files means the app answers the core's
/// "may this go over the slow line?" question by itself (see
/// `slowFileLimit`). Bluetooth is a slow line like the relay; under
/// `offline` it is the only one, and follows the automatic rule.
library;

import 'models.dart';

/// "Connection server" in the advanced settings.
enum ServerMode { official, irohPublic, custom, lanOnly }

/// "Files over a slow line (relay or Bluetooth)" in the advanced settings.
enum SlowLineRule { auto, askLarge, directOnly }

/// What the app remembers on top of the core's settings.
class ConnectionPrefs {
  const ConnectionPrefs({this.rule});

  /// The last answer for slow-line files; restored when leaving "local
  /// network only" (the core's `offline` policy cannot hold it).
  final SlowLineRule? rule;

  Map<String, Object?> toJson() => {'slowLineRule': rule?.name};

  static ConnectionPrefs fromJson(Map<String, Object?> json) {
    for (final v in SlowLineRule.values) {
      if (v.name == json['slowLineRule']) return ConnectionPrefs(rule: v);
    }
    return const ConnectionPrefs();
  }
}

/// What the advanced settings show.
class ConnectionView {
  const ConnectionView({
    required this.server,
    required this.rule,
    required this.relay,
  });

  final ServerMode server;
  final SlowLineRule rule;

  /// The relay the relay setting points at, also while [server] is
  /// [ServerMode.lanOnly] (the core keeps the setting).
  final RelayMode relay;

  /// The slow-line rule in force. With "local network only" the setting
  /// cannot be changed and the only slow line left is Bluetooth, which then
  /// follows the automatic rule.
  SlowLineRule get effectiveRule =>
      server == ServerMode.lanOnly ? SlowLineRule.auto : rule;

  /// Both settings are at their defaults.
  bool get isDefault =>
      server == ServerMode.official && rule == SlowLineRule.auto;

  @override
  bool operator ==(Object other) =>
      other is ConnectionView &&
      other.server == server &&
      other.rule == rule &&
      other.relay == relay;

  @override
  int get hashCode => Object.hash(server, rule, relay);

  @override
  String toString() => 'ConnectionView($server, $rule, $relay)';
}

ConnectionView connectionOf(NodeSettings settings, ConnectionPrefs prefs) {
  final relay = settings.relayMode;
  final server = settings.relayPolicy == RelayPolicy.offline
      ? ServerMode.lanOnly
      : switch (relay) {
          RelayMode.official => ServerMode.official,
          RelayMode.irohPublic => ServerMode.irohPublic,
          RelayMode.custom => ServerMode.custom,
        };
  final rule = switch (settings.relayPolicy) {
    RelayPolicy.directOnly => SlowLineRule.directOnly,
    RelayPolicy.standard =>
      prefs.rule == SlowLineRule.askLarge
          ? SlowLineRule.askLarge
          : SlowLineRule.auto,
    RelayPolicy.offline => prefs.rule ?? SlowLineRule.auto,
  };
  return ConnectionView(server: server, rule: rule, relay: relay);
}

/// The core settings for the answers. [customUrl] is needed for
/// [ServerMode.custom] unless the saved address is kept. "Local network
/// only" only switches the policy, so the relay setting survives.
NodeSettings applyConnection(
  NodeSettings settings, {
  required ServerMode server,
  required SlowLineRule rule,
  String? customUrl,
}) {
  if (server == ServerMode.lanOnly) {
    return settings.copyWith(relayPolicy: RelayPolicy.offline);
  }
  final withRelay = switch (server) {
    ServerMode.official => settings.copyWith(relayMode: RelayMode.official),
    ServerMode.irohPublic => settings.copyWith(relayMode: RelayMode.irohPublic),
    // Changing only the slow-line rule while on a custom relay keeps it.
    _ => settings.copyWith(relayUrl: (customUrl ?? settings.relayUrl)!.trim()),
  };
  return withRelay.copyWith(
    relayPolicy: rule == SlowLineRule.directOnly
        ? RelayPolicy.directOnly
        : RelayPolicy.standard,
  );
}

/// The prefs to keep for the answers.
ConnectionPrefs prefsFor(SlowLineRule rule) => ConnectionPrefs(rule: rule);
