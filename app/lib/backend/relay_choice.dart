/// Checks for a relay address the user types in ("your own relay").
library;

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
