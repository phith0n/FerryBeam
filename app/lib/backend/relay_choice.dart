/// Which relay this device uses, as the settings page presents it, read
/// from the relay setting (`NodeSettings.relayMode` / `relayUrl`):
///
/// * automatic (nothing chosen)         -> [RelayChoice.irohPublic] (the
///   core's default: iroh's public relays)
/// * iroh public                        -> [RelayChoice.irohPublic]
/// * custom, equal to [kOfficialRelay]  -> [RelayChoice.official]
/// * custom, anything else              -> [RelayChoice.custom]
library;

import 'models.dart';

/// FerryBeam's own relay, set at build time
/// (`--dart-define-from-file=config/official.json`). Empty in builds without
/// it (test-hook builds); the settings page then does not offer it.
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

/// True when [url] is the official relay of this build.
bool isOfficialRelay(String url, {String official = kOfficialRelay}) =>
    official.isNotEmpty &&
    normalizeRelayUrl(url) == normalizeRelayUrl(official);

RelayChoice relayChoiceOf(
  NodeSettings settings, {
  String official = kOfficialRelay,
}) => switch (settings.relayMode) {
  RelayMode.automatic || RelayMode.irohPublic => RelayChoice.irohPublic,
  RelayMode.custom =>
    isOfficialRelay(settings.relayUrl ?? '', official: official)
        ? RelayChoice.official
        : RelayChoice.custom,
};

/// The settings after picking [choice] by hand. [custom] must already be
/// valid ([validateRelayUrl]) when [choice] is [RelayChoice.custom].
/// Choosing the official relay also points the server address at the
/// official server when one is configured; other choices leave the server
/// address alone.
NodeSettings withRelayChoice(
  NodeSettings settings,
  RelayChoice choice, {
  String? custom,
  String official = kOfficialRelay,
  String officialServer = kOfficialServer,
}) => switch (choice) {
  RelayChoice.irohPublic => settings.copyWith(relayMode: RelayMode.irohPublic),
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
