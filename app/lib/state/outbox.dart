import 'dart:io';

/// Copies of files the user picked or shared to send (iOS:
/// `Library/Caches/outbox/<n>/<name>`, written by
/// `ios/Runner/FilePicker.swift`; Android: `cache/outbox/<n>/<name>`, written
/// by `MainActivity.kt` for the share sheet and by `pickFiles` in
/// `real_platform_services.dart` for "+"; one folder per file). The core
/// moves them into its own storage when they are sent (`send_files_moving`),
/// so what is left here is mostly empty folders, copies of a send that
/// failed, and copies older versions sent from here directly.
///
/// They are removed when they can no longer be needed:
/// * the timeline entry is deleted (by this device: [remove] at once; by
///   another device: the next [sweep]);
/// * the device starts over ([clear]);
/// * at start, folders no timeline entry points at ([sweep]).
///
/// Never when every current member has downloaded the file: a device that
/// joins later may still want it.
class Outbox {
  Outbox(String root)
    : root = _plain(
        root.endsWith('/') ? root.substring(0, root.length - 1) : root,
      );

  /// On iOS `/var` is a link to `/private/var`; the same file may be named
  /// either way, so compare without the `/private`.
  static String _plain(String path) => path.startsWith('/private/var/')
      ? path.substring('/private'.length)
      : path;

  /// iOS moves an app's data container to a new
  /// `/var/mobile/Containers/Data/Application/<UUID>` on every update, so
  /// paths stored before the update name the old container. Such a path is
  /// read as the same place in the current container; otherwise a sweep
  /// after an update would delete copies the timeline still points at.
  static final _container = RegExp(
    r'^/var/mobile/Containers/Data/Application/[0-9A-Fa-f-]{36}/',
  );

  String _inCurrentContainer(String path) {
    final mine = _container.firstMatch(root);
    final theirs = _container.firstMatch(path);
    if (mine == null || theirs == null) return path;
    return '${mine[0]}${path.substring(theirs.end)}';
  }

  /// Absolute path of the outbox folder.
  final String root;

  /// The `<root>/<n>` folder that holds [path], or null when [path] is not a
  /// file in the outbox.
  String? folderOf(String path) {
    path = _inCurrentContainer(_plain(path));
    final prefix = '$root/';
    if (!path.startsWith(prefix)) return null;
    final rest = path.substring(prefix.length);
    final slash = rest.indexOf('/');
    if (slash <= 0) return null;
    final name = rest.substring(0, slash);
    if (name == '.' || name == '..') return null;
    return '$prefix$name';
  }

  /// Deletes the outbox folder holding [path], if [path] is in the outbox.
  Future<void> remove(String path) async {
    final folder = folderOf(path);
    if (folder == null) return;
    await _delete(Directory(folder));
  }

  /// Deletes every outbox folder not in [keep] (folders from [folderOf]) and
  /// last changed more than [minAge] ago. The age guard protects files that
  /// were just picked and are still being prepared, before their timeline
  /// entry exists. Returns the number of folders deleted.
  Future<int> sweep(
    Set<String> keep, {
    Duration minAge = const Duration(hours: 1),
    DateTime? now,
  }) async {
    final dir = Directory(root);
    if (!await dir.exists()) return 0;
    final cutoff = (now ?? DateTime.now()).subtract(minAge);
    var deleted = 0;
    await for (final entry in dir.list(followLinks: false)) {
      if (entry is! Directory) continue;
      // Compared as "<root>/<name>" (the form [folderOf] gives): the listing
      // joins with the platform separator, "\" on Windows.
      final name = entry.path.split(RegExp(r'[\\/]')).last;
      if (keep.contains('$root/$name')) continue;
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
