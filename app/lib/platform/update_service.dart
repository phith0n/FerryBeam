import 'package:flutter/foundation.dart';

/// A newer FerryBeam for this platform, from the signed update manifest (on
/// iOS from the App Store).
@immutable
class AppUpdate {
  const AppUpdate({
    required this.version,
    required this.url,
    required this.sha256,
    required this.size,
    this.portableUrl,
  });

  /// `X.Y.Z`; on iOS the App Store's version, which may be `X.Y`.
  final String version;

  /// The package: the installer on Windows, the disk image on macOS, the
  /// APK on Android; on iOS the app's App Store page. Always `https`.
  final String url;

  /// Hex SHA-256 of the package at [url]; the download is checked against
  /// it (in Rust) before it is used. Empty on iOS.
  final String sha256;

  /// Bytes of the package at [url]; 0 on iOS.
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

  /// The Sparkle feed next to the manifest, for a Mac copy that installs
  /// updates itself: [manifestUrl] with its last path segment replaced by
  /// `macos/appcast.xml` (`http://127.0.0.1:8123/latest.json` →
  /// `http://127.0.0.1:8123/macos/appcast.xml`).
  String get sparkleFeedUrl =>
      Uri.parse(manifestUrl).resolve('macos/appcast.xml').toString();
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
  /// The newer version for [platform] (`windows`, `macos`, `android`;
  /// `ios` asks the App Store), or null when [currentVersion] is the
  /// newest. Throws when the manifest (or the App Store's answer) cannot be
  /// read or the manifest's signature does not verify.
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
