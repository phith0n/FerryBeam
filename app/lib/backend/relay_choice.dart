/// Which relay this device uses, as the settings page presents it.
///
/// Nothing new is stored: the choice is read back from the saved relay
/// address (`NodeSettings.relayUrl`):
///
/// * empty                         -> [RelayChoice.irohPublic] (the core's
///   built-in default: iroh's public relays)
/// * equal to [kOfficialRelay]     -> [RelayChoice.official]
/// * anything else                 -> [RelayChoice.custom]
library;

import 'models.dart';

/// FerryBeam's own relay, set at build time
/// (`--dart-define=FB_OFFICIAL_RELAY=https://…`). Empty until it is deployed;
/// the settings page then shows the option as not available yet.
const String kOfficialRelay = String.fromEnvironment('FB_OFFICIAL_RELAY');

/// The server that goes with the official relay (mailbox / push), set the
/// same way (`FB_OFFICIAL_SERVER`). Applied together with the official relay.
const String kOfficialServer = String.fromEnvironment('FB_OFFICIAL_SERVER');

enum RelayChoice { official, irohPublic, custom }

/// Compares relay addresses the way a person would: scheme and host without
/// case, a trailing dot on the host and a bare `/` path ignored.
String normalizeRelayUrl(String url) {
  final uri = Uri.tryParse(url.trim());
  if (uri == null || uri.host.isEmpty) return url.trim();
  var host = uri.host.toLowerCase();
  if (host.endsWith('.')) host = host.substring(0, host.length - 1);
  final path = uri.path == '/' ? '' : uri.path;
  final port = uri.hasPort ? ':${uri.port}' : '';
  return '${uri.scheme.toLowerCase()}://$host$port$path';
}

RelayChoice relayChoiceOf(
  String? relayUrl, {
  String official = kOfficialRelay,
}) {
  if (relayUrl == null || relayUrl.trim().isEmpty) {
    return RelayChoice.irohPublic;
  }
  if (official.isNotEmpty &&
      normalizeRelayUrl(relayUrl) == normalizeRelayUrl(official)) {
    return RelayChoice.official;
  }
  return RelayChoice.custom;
}

/// The settings after picking [choice]. [custom] must already be valid
/// ([validateRelayUrl]) when [choice] is [RelayChoice.custom]. Choosing the
/// official relay also points the server address at the official server
/// when one is configured; other choices leave the server address alone.
NodeSettings withRelayChoice(
  NodeSettings settings,
  RelayChoice choice, {
  String? custom,
  String official = kOfficialRelay,
  String officialServer = kOfficialServer,
}) => switch (choice) {
  RelayChoice.irohPublic => settings.copyWith(clearRelayUrl: true),
  RelayChoice.official =>
    officialServer.isEmpty
        ? settings.copyWith(relayUrl: official)
        : settings.copyWith(relayUrl: official, serverUrl: officialServer),
  RelayChoice.custom => settings.copyWith(relayUrl: custom!.trim()),
};

/// Why a typed relay address cannot be used.
enum RelayUrlProblem { empty, notHttps, invalid, hasQuery }

/// `null` when [input] is usable: an `https://` URL with a host and no query
/// or fragment.
RelayUrlProblem? validateRelayUrl(String input) {
  final text = input.trim();
  if (text.isEmpty) return RelayUrlProblem.empty;
  if (text.contains(RegExp(r'\s'))) return RelayUrlProblem.invalid;
  final uri = Uri.tryParse(text);
  if (uri == null) return RelayUrlProblem.invalid;
  if (uri.scheme.toLowerCase() != 'https') return RelayUrlProblem.notHttps;
  if (uri.host.isEmpty || !uri.host.contains('.')) {
    return RelayUrlProblem.invalid;
  }
  if (uri.hasQuery || uri.hasFragment) return RelayUrlProblem.hasQuery;
  return null;
}
