/// The version in `app/pubspec.yaml` (`version: X.Y.Z+N`, without `+N`).
/// A test keeps the two equal.
const appVersionFallback = '1.3.1';

/// The version shown under "About". The release workflow passes the version
/// it builds (`--dart-define=FERRYBEAM_VERSION=X.Y.Z`, next to
/// `--build-name`); builds made by hand show [appVersionFallback].
const appVersion = String.fromEnvironment(
  'FERRYBEAM_VERSION',
  defaultValue: appVersionFallback,
);
