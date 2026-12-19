/// How large a single file may be to go over a shared relay without asking
/// (automatic mode). One place, so the value can later come from the server
/// instead of the build.
library;

import 'connection_choice.dart';
import 'models.dart';

/// Where the limit comes from. Replace [relayFileLimit] to change the source
/// (tests do; a server-provided value can later).
abstract interface class RelayFileLimit {
  /// Largest file in bytes that may go over the relay used by [server]
  /// without asking; `null` means no limit.
  int? maxBytes(ServerMode server);
}

/// From the build: `--dart-define=FB_RELAY_MAX_FILE_MB=100` (default 100).
///
/// FerryBeam's own relay and the iroh public relays are shared and
/// speed-limited, so both get the limit; the user's own relay gets none.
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

/// Largest file in bytes that starts over the slow line [via] without the
/// user saying so, in automatic mode; `null` means no limit.
///
/// Bluetooth costs no server anything, but is as slow as the shared relay,
/// so it uses the shared relay's figure whatever [server] is selected. Over
/// the relay a larger file cannot go at all; over Bluetooth it waits and the
/// user may start it anyway.
int? slowFileLimit(PeerConnection via, ServerMode server) =>
    relayFileLimit.maxBytes(
      via == PeerConnection.bluetooth ? ServerMode.official : server,
    );
