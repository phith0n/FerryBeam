/// How large a single file may be to go over a shared relay at all (the
/// core's `Tuning::shared_relay_file_cap`; the node is started with this
/// value). One place, so the value can later come from the server instead
/// of the build. It is a hard cap: no setting and no answer lifts it. It
/// has nothing to do with the "ask above" size the user picks, and does not
/// apply to Bluetooth or to a direct connection.
library;

import 'connection_choice.dart';

/// Where the cap comes from. Replace [relayFileLimit] to change the source
/// (tests do; a server-provided value can later).
abstract interface class RelayFileLimit {
  /// Largest file in bytes that may go over the relay used by [server];
  /// `null` means no cap.
  int? maxBytes(ServerMode server);
}

/// From the build: `--dart-define=FB_RELAY_MAX_FILE_MB=100` (default 100).
///
/// FerryBeam's own relay and the iroh public relays are shared and
/// speed-limited, so both get the cap; the user's own relay gets none.
class BuildRelayFileLimit implements RelayFileLimit {
  const BuildRelayFileLimit();

  static const int megabytes = int.fromEnvironment(
    'FB_RELAY_MAX_FILE_MB',
    defaultValue: 100,
  );

  @override
  int? maxBytes(ServerMode server) => switch (server) {
    ServerMode.official || ServerMode.irohPublic => megabytes * 1024 * 1024,
    ServerMode.custom || ServerMode.lanOnly => null,
  };
}

/// The source in use.
RelayFileLimit relayFileLimit = const BuildRelayFileLimit();
