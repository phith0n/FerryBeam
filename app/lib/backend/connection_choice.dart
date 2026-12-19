/// The connection settings and how they map onto the core's settings. Two
/// independent answers: the server (under "Advanced settings") and what to
/// do with files on a slow connection (on the settings page itself, "When
/// the connection is slow"):
///
/// | Server (UI)          | core `relay_policy` | core `relay`               |
/// |----------------------|---------------------|----------------------------|
/// | official (default)   | `default`           | official (nothing stored)  |
/// | iroh public          | `default`           | `iroh_public`              |
/// | custom               | `default`           | custom: the user's address |
/// | local network only   | `offline`           | kept as it was             |
///
/// | When the connection is slow (UI)       | core `slow_files`     |
/// |----------------------------------------|-----------------------|
/// | ask above N (default 10 MB) / don't ask | N bytes / `unlimited` |
/// | always wait                            | `never`               |
///
/// A slow line is the relay or Bluetooth; the rule also holds with "local
/// network only", where Bluetooth is the only slow line. Whatever is
/// selected is used; nothing falls back to another choice. The core holds
/// both answers. The app only remembers the last "ask above" answer while
/// "always wait" is selected ([ConnectionPrefs]).
library;

import 'models.dart';

/// "Connection server" in the advanced settings.
enum ServerMode { official, irohPublic, custom, lanOnly }

const int _mb = 1024 * 1024;

/// The sizes "When the connection is slow" offers, in bytes; `null` is
/// "don't ask".
const List<int?> slowLimitStops = [
  1 * _mb,
  5 * _mb,
  10 * _mb,
  25 * _mb,
  50 * _mb,
  100 * _mb,
  null,
];

/// What the app remembers on top of the core's settings.
class ConnectionPrefs {
  const ConnectionPrefs({this.askAbove});

  /// The last "ask above" answer (a size or no limit), shown again when the
  /// user comes back from "never" (the core's `never` cannot hold it).
  final SlowFiles? askAbove;

  Map<String, Object?> toJson() => {
    'slowLimit': askAbove == null ? null : (askAbove!.limit ?? 'unlimited'),
  };

  static ConnectionPrefs fromJson(Map<String, Object?> json) =>
      switch (json['slowLimit']) {
        final int bytes when bytes >= 0 => ConnectionPrefs(
          askAbove: SlowFiles.askAbove(bytes),
        ),
        'unlimited' => const ConnectionPrefs(askAbove: SlowFiles.unlimited()),
        _ => const ConnectionPrefs(),
      };
}

/// What the advanced settings show.
class ConnectionView {
  const ConnectionView({
    required this.server,
    required this.slowFiles,
    required this.askAbove,
    required this.relay,
  });

  final ServerMode server;

  /// The rule in force.
  final SlowFiles slowFiles;

  /// The "ask above" answer: [slowFiles] itself unless that is "never",
  /// then the remembered answer.
  final SlowFiles askAbove;

  /// The relay the relay setting points at, also while [server] is
  /// [ServerMode.lanOnly] (the core keeps the setting).
  final RelayMode relay;

  /// Both settings are at their defaults.
  bool get isDefault =>
      server == ServerMode.official && slowFiles == SlowFiles.standard;

  @override
  bool operator ==(Object other) =>
      other is ConnectionView &&
      other.server == server &&
      other.slowFiles == slowFiles &&
      other.askAbove == askAbove &&
      other.relay == relay;

  @override
  int get hashCode => Object.hash(server, slowFiles, askAbove, relay);

  @override
  String toString() => 'ConnectionView($server, $slowFiles, $relay)';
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
  final rule = settings.slowFiles;
  return ConnectionView(
    server: server,
    slowFiles: rule,
    askAbove: rule.never ? (prefs.askAbove ?? SlowFiles.standard) : rule,
    relay: relay,
  );
}

/// The core settings for the answers. [customUrl] is needed for
/// [ServerMode.custom] unless the saved address is kept. "Local network
/// only" only switches the policy, so the relay setting survives.
NodeSettings applyConnection(
  NodeSettings settings, {
  required ServerMode server,
  required SlowFiles slowFiles,
  String? customUrl,
}) {
  final withRule = settings.copyWith(slowFiles: slowFiles);
  return switch (server) {
    ServerMode.lanOnly => withRule.copyWith(relayPolicy: RelayPolicy.offline),
    ServerMode.official => withRule.copyWith(
      relayPolicy: RelayPolicy.standard,
      relayMode: RelayMode.official,
    ),
    ServerMode.irohPublic => withRule.copyWith(
      relayPolicy: RelayPolicy.standard,
      relayMode: RelayMode.irohPublic,
    ),
    // Changing only the slow-line rule while on a custom relay keeps it.
    ServerMode.custom => withRule.copyWith(
      relayPolicy: RelayPolicy.standard,
      relayUrl: (customUrl ?? settings.relayUrl)!.trim(),
    ),
  };
}
