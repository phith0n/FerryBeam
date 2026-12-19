import 'dart:io';

/// Copies of files the user picked or shared to send (iOS:
/// `Library/Caches/outbox/<n>/<name>`, written by
/// `ios/Runner/FilePicker.swift`; Android: `cache/outbox/<n>/<name>`, written
/// by `MainActivity.kt` for the share sheet and by `pickFiles` in
/// `real_platform_services.dart` for "+"; computers: pictures pasted into
/// the send box, `<pasteDirectory>/<random>/<name>.png`; one folder per
/// file). The core
/// moves them into its own storage when they are sent (`send_files_moving`),
/// and a copy taken out of the send box is deleted with its folder
/// (`PlatformServices.discardCopies`), so what is left here is empty
/// folders, copies of a send that failed, and copies still in a send box
/// when the app was closed or ended.
///
/// They are removed at start, once they are old enough not to belong to a
/// send still being prepared ([sweep]), and when the device starts over
/// ([clear]).
class Outbox {
  Outbox(String root)
    : root = root.endsWith('/') ? root.substring(0, root.length - 1) : root;

  /// Absolute path of the outbox folder.
  final String root;

  /// Deletes every outbox folder last changed more than [minAge] ago. The
  /// age guard protects files that were just picked and are still being
  /// prepared. Returns the number of folders deleted.
  Future<int> sweep({
    Duration minAge = const Duration(hours: 1),
    DateTime? now,
  }) async {
    final dir = Directory(root);
    if (!await dir.exists()) return 0;
    final cutoff = (now ?? DateTime.now()).subtract(minAge);
    var deleted = 0;
    await for (final entry in dir.list(followLinks: false)) {
      if (entry is! Directory) continue;
      final FileStat stat;
      try {
        stat = await entry.stat();
      } on FileSystemException {
        continue;
      }
      if (stat.modified.isAfter(cutoff)) continue;
      if (await _delete(entry)) deleted++;
    }
    return deleted;
  }

  /// Deletes the whole outbox (the device starts over as a new device).
  Future<void> clear() => _delete(Directory(root));

  static Future<bool> _delete(Directory dir) async {
    try {
      if (await dir.exists()) {
        await dir.delete(recursive: true);
        return true;
      }
    } on FileSystemException {
      // Best effort: a copy left behind only costs space.
    }
    return false;
  }
}
