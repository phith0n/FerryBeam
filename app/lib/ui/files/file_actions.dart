import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/platform_services.dart';
import '../../state/app_controller.dart';
import '../format.dart';
import '../scope.dart';
import 'file_kind.dart';
import 'image_viewer.dart';
import 'safe_image.dart';
import '../widgets/adaptive.dart';

/// After saving a file larger than this outside FerryBeam, the user is
/// offered to delete FerryBeam's own copy.
const exportPromptBytes = 100 * 1024 * 1024;

/// What the user can do with a file on the timeline: open it, save it
/// elsewhere, hand it to another app, and on computers drag it out or show
/// it in its folder.
///
/// Received files live in FerryBeam's own storage. Saving or dragging out
/// always copies; FerryBeam's copy stays until the user deletes it.
abstract final class FileActions {
  /// Tap on a file: pictures open in FerryBeam's viewer, everything else in
  /// the system's viewer (Quick Look on iPhone and Mac, the default app on
  /// Android, Windows and Linux). Also for a file sent from this device.
  static Future<void> open(BuildContext context, FileItem item) async {
    final file = openableFile(item);
    final path = viewablePath(item);
    if (isImageFile(item.name, item.mime) && path != null) {
      // Too big (or too many pixels) to decode here: the system's viewer
      // renders it in its own process instead.
      if (file != null && !await safeToDecode(path)) {
        if (context.mounted) await preview(context, item, file);
        return;
      }
      if (context.mounted) await ImageViewer.show(context, item);
      return;
    }
    if (file == null) return;
    await preview(context, item, file);
  }

  /// The system's viewer for [file]; offers "open with" when there is none.
  static Future<void> preview(
    BuildContext context,
    FileItem item,
    LocalFile file,
  ) async {
    final platform = AppScope.platformOf(context);
    if (_looksLikeProgram(file)) {
      await _programWarning(context, item, file);
      return;
    }
    final result = await _guard(() => platform.preview(file));
    if (!context.mounted) return;
    switch (result) {
      case OpenResult.opened:
        return;
      case OpenResult.noApp:
        await _noAppDialog(context, item, file);
      case OpenResult.dangerous:
        await _programWarning(context, item, file);
      case OpenResult.failed || null:
        _snack(context, L10n.of(context).fileOpenFailed);
    }
  }

  /// "Open with another app".
  static Future<void> openWith(BuildContext context, FileItem item) async {
    final file = openableFile(item);
    if (file == null) return;
    if (_looksLikeProgram(file)) {
      await _programWarning(context, item, file);
      return;
    }
    final result = await _guard(
      () => AppScope.platformOf(context).openWith(file),
    );
    if (!context.mounted) return;
    if (result == OpenResult.dangerous) {
      await _programWarning(context, item, file);
    } else if (result == null || result == OpenResult.failed) {
      _snack(context, L10n.of(context).fileOpenFailed);
    }
  }

  /// The file of [item] FerryBeam keeps and can hand out ([keptFile]).
  static LocalFile? kept(BuildContext context, FileItem item) =>
      keptFile(item, desktop: AppScope.platformOf(context).isDesktop);

  /// "Show in folder" (computers): the file FerryBeam keeps, selected in
  /// Explorer, Finder or the Linux file manager. Only for that file: a copy
  /// saved elsewhere may have been moved or deleted since, and FerryBeam
  /// does not track it.
  static Future<void> reveal(BuildContext context, FileItem item) async {
    final file = kept(context, item);
    if (file == null) return;
    final platform = AppScope.platformOf(context);
    await _guard(() => platform.reveal(file.path));
  }

  /// "Copy image": the picture on the clipboard, to paste into another app
  /// (a chat, a document). Says briefly how it went.
  static Future<void> copyImage(BuildContext context, FileItem item) async {
    final path = viewablePath(item);
    if (path == null) return;
    final l = L10n.of(context);
    final platform = AppScope.platformOf(context);
    final messenger = ScaffoldMessenger.of(context);
    // Android hands over the file itself; elsewhere FerryBeam decodes it,
    // under the same limits as for showing it.
    final copied =
        (platform.isAndroid || await safeToDecode(path)) &&
        await _guard(() => platform.copyImage(path)) == true;
    messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text(copied ? l.imageCopied : l.imageCopyFailed),
          duration: const Duration(milliseconds: 1400),
        ),
      );
  }

  /// Windows and Linux: known to run something when opened, decided here
  /// without asking the native side ([isProgramFile]). The native side also
  /// checks with the system (`AssocIsDangerous` on Windows, the content type
  /// GIO sniffs on Linux) and answers [OpenResult.dangerous] for types this
  /// list misses.
  static bool _looksLikeProgram(LocalFile file) => isProgramFile(file.name);

  /// Save a copy outside FerryBeam: the photo library or Files on a phone,
  /// a "Save as" dialog (starting in Downloads) on a computer.
  static Future<void> save(BuildContext context, FileItem item) async {
    final file = kept(context, item);
    if (file == null) return;
    final l = L10n.of(context);
    final platform = AppScope.platformOf(context);
    final app = AppScope.read(context);
    final messenger = ScaffoldMessenger.of(context);
    String done;
    if (platform.isDesktop) {
      final dest = await _guard(() => platform.pickSaveLocation(file.name));
      if (dest == null) return;
      final copied = await _guard(() async {
        await platform.copyOut(file.path, dest);
        return true;
      });
      if (copied != true) {
        _show(messenger, l.fileSaveFailed);
        return;
      }
      done = l.fileSavedDone;
    } else {
      final result = await _guard(() => platform.saveToPhone(file));
      if (result == null) {
        _show(messenger, l.fileSaveFailed);
        return;
      }
      if (!result.saved) return;
      done = result.savedTo == SavedTo.photos
          ? l.fileSavedToPhotos
          : l.fileSavedDone;
    }
    await app.markExported(item.id);
    if (!context.mounted) return;
    await _afterExport(context, item, done);
  }

  /// Computers: drag the file out of the window (to the desktop or a
  /// folder). Called when a mouse drag starts on the file.
  static Future<void> dragOut(BuildContext context, FileItem item) async {
    final platform = AppScope.platformOf(context);
    final file = kept(context, item);
    if (file == null || !platform.canDragOut) return;
    final copied = await _guard(() => platform.dragOut(file));
    if (copied != true || !context.mounted) return;
    await AppScope.read(context).markExported(item.id);
    if (!context.mounted) return;
    await _afterExport(context, item, L10n.of(context).fileSavedDone);
  }

  /// Large files: offer to free FerryBeam's copy right away. Smaller ones:
  /// just say it worked.
  static Future<void> _afterExport(
    BuildContext context,
    FileItem item,
    String done,
  ) async {
    final messenger = ScaffoldMessenger.of(context);
    if (item.size <= exportPromptBytes) {
      _show(messenger, done);
      return;
    }
    final l = L10n.of(context);
    final app = AppScope.read(context);
    final remove = await showFbDialog<bool>(
      context: context,
      builder: (context) => FbAlertDialog(
        key: const ValueKey('export-free-dialog'),
        content: Text(l.exportFreeSpace(formatBytes(item.size))),
        actions: [
          FbDialogAction(
            label: l.keepInFerryBeam,
            onPressed: () => Navigator.pop(context, false),
          ),
          FbDialogAction(
            label: l.deleteFromFerryBeam,
            primary: true,
            onPressed: () => Navigator.pop(context, true),
          ),
        ],
      ),
    );
    if (remove != true) return;
    await removeLocal(messenger, l, app, item);
  }

  /// Deletes FerryBeam's copy of [item] and says so.
  static Future<void> removeLocal(
    ScaffoldMessengerState messenger,
    L10n l,
    AppController app,
    FileItem item,
  ) async {
    try {
      await app.deleteStored(item.id);
      _show(messenger, l.fileRemovedLocal);
    } catch (_) {
      _show(messenger, l.fileRemoveFailed);
    }
  }

  static Future<void> _noAppDialog(
    BuildContext context,
    FileItem item,
    LocalFile file,
  ) async {
    final l = L10n.of(context);
    final choice = await showFbDialog<String>(
      context: context,
      builder: (context) => FbAlertDialog(
        key: const ValueKey('no-app-dialog'),
        title: Text(l.fileNoAppTitle),
        content: Text(l.fileNoAppBody),
        actions: [
          FbDialogAction(
            label: l.cancel,
            onPressed: () => Navigator.pop(context),
          ),
          // Not for a file sent from where the user keeps it: they have
          // it already.
          if (kept(context, item) != null)
            FbDialogAction(
              label: l.fileSave,
              onPressed: () => Navigator.pop(context, 'save'),
            ),
          FbDialogAction(
            label: l.fileOpenWith,
            primary: true,
            onPressed: () => Navigator.pop(context, 'with'),
          ),
        ],
      ),
    );
    if (!context.mounted) return;
    switch (choice) {
      case 'with':
        await openWith(context, item);
      case 'save':
        await save(context, item);
    }
  }

  /// A file that would run something is never opened from FerryBeam. The
  /// user can find it in its folder (on Windows opening it there goes
  /// through Windows' own checks: it carries the "from the Internet" mark)
  /// or save a copy elsewhere. The Linux text promises no second check:
  /// whether the file manager asks depends on the desktop.
  static Future<void> _programWarning(
    BuildContext context,
    FileItem item,
    LocalFile file,
  ) async {
    final l = L10n.of(context);
    final platform = AppScope.platformOf(context);
    final choice = await showFbDialog<String>(
      context: context,
      builder: (context) => FbAlertDialog(
        key: const ValueKey('program-dialog'),
        title: Text(l.fileProgramTitle),
        content: Text(
          defaultTargetPlatform == TargetPlatform.linux
              ? l.fileProgramBodyLinux
              : l.fileProgramBody,
        ),
        actions: [
          FbDialogAction(
            label: l.cancel,
            onPressed: () => Navigator.pop(context),
          ),
          if (kept(context, item) != null)
            FbDialogAction(
              label: l.fileSaveAs,
              onPressed: () => Navigator.pop(context, 'save'),
            ),
          FbDialogAction(
            label: l.showInFolder,
            primary: true,
            onPressed: () => Navigator.pop(context, 'reveal'),
          ),
        ],
      ),
    );
    if (!context.mounted) return;
    switch (choice) {
      case 'reveal':
        await _guard(() => platform.reveal(file.path));
      case 'save':
        await save(context, item);
    }
  }

  /// Runs a platform call; a thrown error becomes null.
  static Future<T?> _guard<T>(Future<T> Function() body) async {
    try {
      return await body();
    } catch (e) {
      debugPrint('FerryBeam: file action failed: $e');
      return null;
    }
  }

  static void _snack(BuildContext context, String text) =>
      _show(ScaffoldMessenger.of(context), text);

  static void _show(ScaffoldMessengerState messenger, String text) {
    messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text)));
  }
}
