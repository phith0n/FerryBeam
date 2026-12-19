import 'dart:async';
import 'dart:io';

/// Outcome of "Test connection" for a relay address.
sealed class RelayProbeResult {
  const RelayProbeResult();
}

class RelayProbeOk extends RelayProbeResult {
  const RelayProbeOk(this.elapsed);

  final Duration elapsed;
}

enum RelayProbeFailure {
  /// The name does not resolve.
  notFound,

  /// No answer within the time limit.
  timeout,

  /// TLS failed (certificate invalid, wrong host).
  certificate,

  /// Something answered, but not like an iroh relay.
  unexpectedStatus,

  /// Connection refused, network down and anything else.
  unreachable,
}

class RelayProbeFailed extends RelayProbeResult {
  const RelayProbeFailed(this.reason, {this.status, this.detail});

  final RelayProbeFailure reason;
  final int? status;
  final String? detail;
}

typedef RelayProber = Future<RelayProbeResult> Function(Uri relay);

/// What "Test connection" uses; widget tests replace it so they never touch
/// the network.
RelayProber relayProber = probeRelay;

/// Checks that [relay] looks like a working iroh relay.
///
/// iroh relays answer `GET /generate_204` with 204 (the connectivity probe
/// iroh clients themselves use, see deploy/README.md). It is tried over
/// HTTPS first (what the app will use) and then over plain HTTP on port 80,
/// where iroh clients normally ask for it.
Future<RelayProbeResult> probeRelay(
  Uri relay, {
  Duration timeout = const Duration(seconds: 6),
}) async {
  final client = HttpClient()..connectionTimeout = timeout;
  final watch = Stopwatch()..start();
  RelayProbeFailed? firstFailure;
  try {
    for (final scheme in const ['https', 'http']) {
      final uri = relay.replace(
        scheme: scheme,
        port: scheme == 'http' ? 80 : (relay.hasPort ? relay.port : 443),
        path: '/generate_204',
      );
      try {
        final request = await client.getUrl(uri).timeout(timeout);
        request.followRedirects = false;
        final response = await request.close().timeout(timeout);
        await response.drain<void>();
        if (response.statusCode == 204) return RelayProbeOk(watch.elapsed);
        firstFailure ??= RelayProbeFailed(
          RelayProbeFailure.unexpectedStatus,
          status: response.statusCode,
        );
      } on TimeoutException {
        firstFailure ??= const RelayProbeFailed(RelayProbeFailure.timeout);
      } on HandshakeException catch (e) {
        firstFailure ??= RelayProbeFailed(
          RelayProbeFailure.certificate,
          detail: e.message,
        );
        // The app talks to the relay over HTTPS: a bad certificate is
        // fatal even if plain HTTP would answer.
        break;
      } on SocketException catch (e) {
        final lookup =
            e.osError?.message.toLowerCase().contains('host') == true ||
            e.message.toLowerCase().contains('lookup');
        firstFailure ??= RelayProbeFailed(
          lookup ? RelayProbeFailure.notFound : RelayProbeFailure.unreachable,
          detail: e.osError?.message ?? e.message,
        );
        // A name that does not resolve will not resolve over HTTP either.
        if (lookup) break;
      } on HttpException catch (e) {
        firstFailure ??= RelayProbeFailed(
          RelayProbeFailure.unreachable,
          detail: e.message,
        );
      }
    }
  } finally {
    client.close(force: true);
  }
  return firstFailure ?? const RelayProbeFailed(RelayProbeFailure.unreachable);
}
