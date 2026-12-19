/// The advanced connection settings and how they map onto the core's
/// settings (relay policy, relay setting, server address). The core has
/// three policies (`default` / `direct_only` / `offline`) and a relay
/// setting (`default` = nothing chosen, `iroh_public`, or one custom
/// address). What the core cannot hold ("automatic" versus "ask me" for
/// slow files, which are both the `default` policy) lives in
/// [ConnectionPrefs], kept by the app.
///
/// | Server (UI)          | Slow-line files (UI) | core policy   | relay setting                 | server address |
/// |----------------------|----------------------|---------------|-------------------------------|----------------|
/// | automatic            | automatic            | `default`     | `default` (nothing chosen)    | kept           |
/// | automatic / any      | ask me               | `default`     | (as for the server)           | (as for the server) |
/// | official             | …                    | …             | custom: the official address  | the official server |
/// | iroh public          | …                    | …             | `iroh_public`                 | kept           |
/// | custom               | …                    | …             | custom: the user's address    | kept           |
/// | any                  | direct only          | `direct_only` | (as for the server)           | (as for the server) |
/// | local network only   | (remembered)         | `offline`     | kept as it was                | kept           |
///
/// "Automatic" for slow-line files means the app answers the core's
/// "may this go over the relay?" question with yes by itself.
library;

import 'models.dart';
import 'relay_choice.dart';

/// "Connection server" in the advanced settings.
enum ServerMode { auto, official, irohPublic, custom, lanOnly }

/// "Files over a slow line (relay)" in the advanced settings.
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
  final RelayChoice relay;

  /// Both settings are at their defaults.
  bool get isDefault => server == ServerMode.auto && rule == SlowLineRule.auto;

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

ConnectionView connectionOf(
  NodeSettings settings,
  ConnectionPrefs prefs, {
  String official = kOfficialRelay,
}) {
  final relay = relayChoiceOf(settings, official: official);
  final ServerMode server;
  if (settings.relayPolicy == RelayPolicy.offline) {
    server = ServerMode.lanOnly;
  } else if (settings.relayMode == RelayMode.automatic) {
    server = ServerMode.auto;
  } else {
    server = switch (relay) {
      RelayChoice.official => ServerMode.official,
      RelayChoice.irohPublic => ServerMode.irohPublic,
      RelayChoice.custom => ServerMode.custom,
    };
  }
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
/// "Automatic" returns the relay setting to "nothing chosen".
NodeSettings applyConnection(
  NodeSettings settings, {
  required ServerMode server,
  required SlowLineRule rule,
  String? customUrl,
  String official = kOfficialRelay,
  String officialServer = kOfficialServer,
}) {
  final RelayChoice? choice = switch (server) {
    ServerMode.lanOnly || ServerMode.auto => null,
    ServerMode.official => RelayChoice.official,
    ServerMode.irohPublic => RelayChoice.irohPublic,
    ServerMode.custom => RelayChoice.custom,
  };
  if (server == ServerMode.lanOnly) {
    return settings.copyWith(relayPolicy: RelayPolicy.offline);
  }
  final withRelay = choice == null
      ? settings.copyWith(relayMode: RelayMode.automatic)
      : withRelayChoice(
          settings,
          choice,
          // Changing only the slow-line rule while on a custom relay keeps it.
          custom: customUrl ?? settings.relayUrl,
          official: official,
          officialServer: officialServer,
        );
  return withRelay.copyWith(
    relayPolicy: rule == SlowLineRule.directOnly
        ? RelayPolicy.directOnly
        : RelayPolicy.standard,
  );
}

/// The prefs to keep for the answers.
ConnectionPrefs prefsFor(SlowLineRule rule) => ConnectionPrefs(rule: rule);
