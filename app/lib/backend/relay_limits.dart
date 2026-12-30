/// How large a single file may be to go over a shared relay at all (the
/// core's `Tuning::shared_relay_file_cap`; the node is started with this
/// value). It is a hard cap: no setting and no answer lifts it, only a plan
/// raises it on the official relay (the core's `server_link::relay_file_cap`
/// does the same). It has nothing to do with the "ask above" size the user picks, and does not
/// apply to Bluetooth or to a direct connection.
library;

import 'dart:math';

import 'connection_choice.dart';
import 'models.dart';

/// Where the cap comes from. Replace [relayFileLimit] to change the source.
abstract interface class RelayFileLimit {
  /// Largest file in bytes that may go over the relay used by [server] for
  /// a device covered by [plan]; `null` means no cap.
  int? maxBytes(ServerMode server, {Plan? plan});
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

  static const int _bytes = megabytes * 1024 * 1024;

  @override
  int? maxBytes(ServerMode server, {Plan? plan}) => switch (server) {
    ServerMode.official => max(_bytes, plan?.relayFileCap ?? 0),
    ServerMode.irohPublic => _bytes,
    ServerMode.custom || ServerMode.lanOnly => null,
  };
}

/// The source in use.
RelayFileLimit relayFileLimit = const BuildRelayFileLimit();
