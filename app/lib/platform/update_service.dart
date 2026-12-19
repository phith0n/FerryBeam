import 'package:flutter/foundation.dart';

/// A newer FerryBeam for this platform, from the signed update manifest.
@immutable
class AppUpdate {
  const AppUpdate({
    required this.version,
    required this.url,
    required this.sha256,
    required this.size,
    this.portableUrl,
  });

  /// `X.Y.Z`.
  final String version;

  /// The package: the installer on Windows, the disk image on macOS, the
  /// APK on Android. Always `https`.
  final String url;

  /// Hex SHA-256 of the package at [url]; the download is checked against
  /// it (in Rust) before it is used.
  final String sha256;

  /// Bytes of the package at [url].
  final int size;

  /// Windows only: the portable zip, for a copy of FerryBeam that was not
  /// installed with the installer.
  final String? portableUrl;

  @override
  bool operator ==(Object other) =>
      other is AppUpdate &&
      other.version == version &&
      other.url == url &&
      other.sha256 == sha256 &&
      other.size == size &&
      other.portableUrl == portableUrl;

  @override
  int get hashCode => Object.hash(version, url, sha256, size, portableUrl);

  @override
  String toString() => 'AppUpdate($version)';
}

/// Where the manifest is read from instead of FerryBeam's own: test builds
/// only (`--update-url`, `--update-key-file`). Builds for users never have
/// one.
@immutable
class UpdateSource {
  const UpdateSource({required this.manifestUrl, required this.publicKeyPem});

  final String manifestUrl;

  /// The public key the manifest's signature must verify with (PEM).
  final String publicKeyPem;
}

/// A check or download that did not work. [code] is the bridge's error
/// code; [message] is English, for the log only.
class UpdateFailure implements Exception {
  const UpdateFailure(this.code, this.message);

  final String code;
  final String message;

  @override
  String toString() => 'UpdateFailure($code: $message)';
}

/// The seam to the update check in the Rust bridge (`RustUpdateService` in
/// `rust_update_service.dart`); tests use a fake.
abstract interface class UpdateService {
  /// The newer version for [platform] (`windows`, `macos`, `android`), or
  /// null when [currentVersion] is the newest. Throws when the manifest
  /// cannot be read or its signature does not verify.
  Future<AppUpdate?> check(String platform, String currentVersion);

  /// Downloads the package at [AppUpdate.url] into [dest] and checks its
  /// size and SHA-256; [onProgress] gets the bytes received so far. Throws
  /// on any failure (nothing usable is left at [dest] then).
  Future<void> download(
    AppUpdate update,
    String dest,
    void Function(int received) onProgress,
  );
}
