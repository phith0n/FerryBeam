import 'dart:async';

import 'package:flutter/foundation.dart' show visibleForTesting;

import '../src/rust/api/node.dart' show FbError;
import '../src/rust/api/update.dart';
import 'update_service.dart';

/// [UpdateService] over the Rust bridge (`app/rust/src/api/update.rs`): the
/// manifest is fetched and its signature verified there, and the package is
/// downloaded and its SHA-256 checked there.
///
/// The only file that names the generated update bindings, so a change to
/// them is fixed here.
class RustUpdateService implements UpdateService {
  /// [testSource]: another manifest and key (test builds only); null in
  /// builds for users, where the bridge uses FerryBeam's own.
  RustUpdateService({this.testSource});

  final UpdateSource? testSource;

  /// How often the download's progress is read while it runs.
  static const progressInterval = Duration(milliseconds: 200);

  FbUpdateSource? get _source {
    final s = testSource;
    return s == null
        ? null
        : FbUpdateSource(
            manifestUrl: s.manifestUrl,
            publicKeyPem: s.publicKeyPem,
          );
  }

  @override
  Future<AppUpdate?> check(String platform, String currentVersion) async {
    try {
      final found = await checkUpdate(
        platform: platform,
        currentVersion: currentVersion,
        testSource: _source,
      );
      return found == null ? null : fromBridge(found);
    } on FbError catch (e) {
      throw UpdateFailure(e.code, e.message);
    }
  }

  @override
  Future<void> download(
    AppUpdate update,
    String dest,
    void Function(int received) onProgress,
  ) async {
    final poll = Timer.periodic(
      progressInterval,
      (_) => onProgress(updateDownloadProgress().toInt()),
    );
    try {
      await downloadUpdate(
        update: _toBridge(update),
        dest: dest,
        testSource: _source,
      );
      onProgress(update.size);
    } on FbError catch (e) {
      throw UpdateFailure(e.code, e.message);
    } finally {
      poll.cancel();
    }
  }

  @visibleForTesting
  static AppUpdate fromBridge(FbUpdate u) => AppUpdate(
    version: u.version,
    url: u.url,
    sha256: u.sha256,
    size: u.size.toInt(),
    portableUrl: u.portableUrl,
    notes: {for (final n in u.notes) n.language: n.text},
    urgency: switch (u.urgency) {
      FbUrgency.normal => UpdateUrgency.normal,
      FbUrgency.important => UpdateUrgency.important,
      FbUrgency.required_ => UpdateUrgency.required,
    },
  );

  /// The download only uses the package's address, hash and size; notes
  /// and urgency are not sent back.
  static FbUpdate _toBridge(AppUpdate u) => FbUpdate(
    version: u.version,
    url: u.url,
    sha256: u.sha256,
    size: BigInt.from(u.size),
    portableUrl: u.portableUrl,
    notes: const [],
    urgency: FbUrgency.normal,
  );
}
