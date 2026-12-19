/// Lines from the Dart side into the persistent log
/// (`<data dir>/logs/ferrybeam.log`, as `app::dart: ...`), next to the
/// core's own lines. `main` connects [sink] to the bridge's `write_log`;
/// without it (tests, the demo backend) nothing is written.
///
/// Only what helps to tell afterwards what happened on a user's device:
/// lifecycle, pushes, platform errors that are otherwise swallowed. Never
/// message text, file names, tokens or pairing codes. Device ids are cut to
/// their first 8 characters by the log's masking.
abstract final class AppLog {
  /// `(level, message)`; `level` is `info` or `warn`.
  static void Function(String level, String message)? sink;

  static void info(String message) => _write('info', message);

  static void warn(String message) => _write('warn', message);

  static void _write(String level, String message) {
    final write = sink;
    if (write == null) return;
    try {
      write(level, message);
    } catch (_) {
      // Logging never breaks the app.
    }
  }
}
