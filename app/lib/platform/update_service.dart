import 'package:flutter/foundation.dart';

/// How strongly the signed manifest asks this copy to update (the
/// manifest's `important_below` and `required_below`, compared with this
/// app's version in Rust). Ordered from weakest to strongest.
enum UpdateUrgency {
  /// An ordinary update: offered, and "Later" puts it off.
  normal,

  /// Shown whatever "Later" and the automatic-check switch say.
  important,

  /// As [important], and the app refuses to send until it is updated.
  required;

  /// [important] or [required].
  bool get urgent => this != normal;
}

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
    this.notes = const {},
    this.urgency = UpdateUrgency.normal,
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

  /// What the version brings, by language (`en`, `zh`, `zh-hant`): plain text,
  /// lines separated by `\n`, as the manifest gives it (cleaned in Rust).
  /// Empty when the manifest has none.
  final Map<String, String> notes;

  /// How strongly this copy is asked to update.
  final UpdateUrgency urgency;

  /// The notes in [language] (the app's UI language), else the English
  /// ones, else null.
  String? notesIn(String language) => notes[language] ?? notes['en'];

  @override
  bool operator ==(Object other) =>
      other is AppUpdate &&
      other.version == version &&
      other.url == url &&
      other.sha256 == sha256 &&
      other.size == size &&
      other.portableUrl == portableUrl &&
      mapEquals(other.notes, notes) &&
      other.urgency == urgency;

  @override
  int get hashCode => Object.hash(
    version,
    url,
    sha256,
    size,
    portableUrl,
    Object.hashAllUnordered(notes.entries.map((e) => (e.key, e.value))),
    urgency,
  );

  @override
  String toString() => 'AppUpdate($version, ${urgency.name})';
}

/// Where the manifest is read from instead of FerryBeam's own: test builds
/// only (`--update-url`, `--update-key-file`). Builds for users never have
/// one. On iOS [manifestUrl] stands for Apple's lookup, and the bridge reads
/// the manifest next to it (`latest.json` in place of its last path
/// segment), verified with [publicKeyPem].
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
