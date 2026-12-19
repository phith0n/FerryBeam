import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../files/file_actions.dart';
import '../files/file_kind.dart';
import '../scope.dart';
import '../widgets/action_menu.dart';
import '../widgets/adaptive.dart';

/// What a timeline entry offers besides its main action (a tap opens a
/// file) and the answers a transfer is waiting for, which stay on the entry
/// itself. One list for the entry's "…" menu and for the picture viewer's
/// menu; [showActionMenu] decides how it looks.
List<MenuAction> entryActions(BuildContext context, TimelineItem item) {
  final l = L10n.of(context);
  final desktop = AppScope.platformOf(context).isDesktop;
  return [
    if (item is TextItem)
      MenuAction(
        id: 'copy',
        icon: Icons.copy_rounded,
        label: l.copy,
        run: () => _copyText(context, item),
      ),
    if (item is FileItem) ...[
      if (isImageFile(item.name, item.mime) && viewablePath(item) != null)
        MenuAction(
          id: 'copyImage',
          icon: Icons.copy_rounded,
          label: l.imageCopy,
          run: () => FileActions.copyImage(context, item),
        ),
      // Received into FerryBeam's storage. ("Show in folder" is not
      // offered: that folder is FerryBeam's own; saving makes the user's
      // copy.)
      if (receivedFile(item) != null) ...[
        MenuAction(
          id: 'save',
          icon: desktop ? Icons.save_alt_rounded : Icons.download_rounded,
          label: desktop ? l.fileSaveAs : l.fileSave,
          run: () => FileActions.save(context, item),
        ),
        MenuAction(
          id: 'openWith',
          icon: Icons.open_in_new_rounded,
          label: l.fileOpenWith,
          run: () => FileActions.openWith(context, item),
        ),
      ],
    ],
    MenuAction(
      id: 'delete',
      icon: Icons.delete_outline_rounded,
      label: l.delete,
      run: () => _delete(context, item),
    ),
  ];
}

/// The "…" of pictures shown together as a grid: what applies to all of
/// them. One picture's own actions are in the viewer (tap the picture).
List<MenuAction> pictureGroupActions(
  BuildContext context,
  List<FileItem> items,
) {
  final l = L10n.of(context);
  return [
    MenuAction(
      id: 'deleteAll',
      icon: Icons.delete_outline_rounded,
      label: l.picturesDelete(items.length),
      run: () => _deleteAll(context, items),
    ),
  ];
}

/// Asks once, then deletes every picture of the grid from every device.
Future<void> _deleteAll(BuildContext context, List<FileItem> items) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final confirmed = await showFbDialog<bool>(
    context: context,
    builder: (context) => FbAlertDialog(
      title: Text(l.picturesDeleteTitle(items.length)),
      content: Text(l.picturesDeleteBody),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context, false),
        ),
        FbDialogAction(
          label: l.delete,
          primary: true,
          destructive: true,
          onPressed: () => Navigator.pop(context, true),
        ),
      ],
    ),
  );
  if (confirmed != true) return;
  for (final item in items) {
    await app.delete(item.id);
  }
}

Future<void> _copyText(BuildContext context, TextItem item) async {
  final l = L10n.of(context);
  final messenger = ScaffoldMessenger.of(context);
  await AppScope.platformOf(context).copyText(item.text);
  messenger
    ..hideCurrentSnackBar()
    ..showSnackBar(
      SnackBar(
        content: Text(l.copied),
        duration: const Duration(milliseconds: 1400),
      ),
    );
}

/// Asks first; deleting removes the entry from every device.
Future<void> _delete(BuildContext context, TimelineItem item) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final confirmed = await showFbDialog<bool>(
    context: context,
    builder: (context) => FbAlertDialog(
      title: Text(l.deleteTitle),
      content: Text(l.deleteBody),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context, false),
        ),
        FbDialogAction(
          label: l.delete,
          primary: true,
          destructive: true,
          onPressed: () => Navigator.pop(context, true),
        ),
      ],
    ),
  );
  if (confirmed == true) await app.delete(item.id);
}
