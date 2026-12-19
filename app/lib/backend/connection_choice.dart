/// The advanced connection settings and how they map onto the core's
/// settings (relay policy + relay address). The core is not changed: it
/// still has three policies (`default` / `direct_only` / `offline`) and one
/// optional relay address. What the core cannot hold ("automatic" versus an
/// explicit pick of the same relay, and "automatic" versus "ask me" for slow
/// files, which are both the `default` policy) lives in [ConnectionPrefs],
/// kept by the app.
///
/// | Server (UI)          | Slow-line files (UI) | core policy   | relay address               |
/// |----------------------|----------------------|---------------|-----------------------------|
/// | automatic            | automatic            | `default`     | official if built in, else none (= iroh public) |
/// | automatic / any      | ask me               | `default`     | (as for the server)         |
/// | official             | …                    | …             | the official address        |
/// | iroh public          | …                    | …             | none                        |
/// | custom               | …                    | …             | the user's address          |
/// | any                  | direct only          | `direct_only` | (as for the server)         |
/// | local network only   | (remembered)         | `offline`     | kept as it was              |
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
  const ConnectionPrefs({this.explicitServer, this.rule});

  /// [ServerMode.official] or [ServerMode.irohPublic] when the user picked
  /// it by hand, so it is not shown as "automatic" just because it is what
  /// automatic would pick today.
  final ServerMode? explicitServer;

  /// The last answer for slow-line files; restored when leaving "local
  /// network only" (the core's `offline` policy cannot hold it).
  final SlowLineRule? rule;

  Map<String, Object?> toJson() => {
    'explicitServer': explicitServer?.name,
    'slowLineRule': rule?.name,
  };

  static ConnectionPrefs fromJson(Map<String, Object?> json) {
    T? pick<T extends Enum>(List<T> values, Object? name) {
      for (final v in values) {
        if (v.name == name) return v;
      }
      return null;
    }

    return ConnectionPrefs(
      explicitServer: pick(ServerMode.values, json['explicitServer']),
      rule: pick(SlowLineRule.values, json['slowLineRule']),
    );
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

  /// The relay the saved address points at, also while [server] is
  /// [ServerMode.lanOnly] (the core keeps the address).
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

/// The relay "automatic" means in this build.
RelayChoice autoRelay({String official = kOfficialRelay}) =>
    official.isNotEmpty ? RelayChoice.official : RelayChoice.irohPublic;

ConnectionView connectionOf(
  NodeSettings settings,
  ConnectionPrefs prefs, {
  String official = kOfficialRelay,
}) {
  final relay = relayChoiceOf(settings.relayUrl, official: official);
  final ServerMode server;
  if (settings.relayPolicy == RelayPolicy.offline) {
    server = ServerMode.lanOnly;
  } else if (relay == RelayChoice.custom) {
    server = ServerMode.custom;
  } else if (relay == autoRelay(official: official) &&
      prefs.explicitServer == null) {
    server = ServerMode.auto;
  } else {
    server = relay == RelayChoice.official
        ? ServerMode.official
        : ServerMode.irohPublic;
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
/// only" only switches the policy, so the relay address survives.
NodeSettings applyConnection(
  NodeSettings settings, {
  required ServerMode server,
  required SlowLineRule rule,
  String? customUrl,
  String official = kOfficialRelay,
  String officialServer = kOfficialServer,
}) {
  final RelayChoice? choice = switch (server) {
    ServerMode.lanOnly => null,
    ServerMode.auto => autoRelay(official: official),
    ServerMode.official => RelayChoice.official,
    ServerMode.irohPublic => RelayChoice.irohPublic,
    ServerMode.custom => RelayChoice.custom,
  };
  if (choice == null) {
    return settings.copyWith(relayPolicy: RelayPolicy.offline);
  }
  final withRelay = withRelayChoice(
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
ConnectionPrefs prefsFor(ServerMode server, SlowLineRule rule) =>
    ConnectionPrefs(
      explicitServer:
          server == ServerMode.official || server == ServerMode.irohPublic
          ? server
          : null,
      rule: rule,
    );
