import 'dart:io';

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/platform_services.dart';
import '../files/file_actions.dart';
import '../files/file_kind.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/action_menu.dart';
import '../widgets/adaptive.dart';
import 'send_to.dart';

/// What a message offers besides its main action (a tap opens a file) and
/// the answers a transfer is waiting for, which stay on the message itself.
/// One list for the message's "…" menu and for the picture viewer's menu;
/// [showActionMenu] decides how it looks. Deleting comes in two, both asked
/// first: "Delete" takes it off this device only, "Delete from all devices"
/// off every device it was between.
List<MenuAction> entryActions(BuildContext context, TimelineItem item) {
  final l = L10n.of(context);
  final desktop = AppScope.platformOf(context).isDesktop;
  if (item is FileItem &&
      useCupertino(context) &&
      isImageFile(item.name, item.mime) &&
      viewablePath(item) != null) {
    return _iPhonePictureActions(context, item);
  }
  return [
    if (item is TextItem)
      MenuAction(
        id: 'copy',
        icon: Icons.copy_rounded,
        label: l.copy,
        run: () => copyEntryText(context, item),
      ),
    if (item is FileItem) ...[
      if (isImageFile(item.name, item.mime) && viewablePath(item) != null)
        MenuAction(
          id: 'copyImage',
          icon: Icons.copy_rounded,
          label: l.imageCopy,
          run: () => FileActions.copyImage(context, item),
        ),
      // Received into FerryBeam's storage, or a pasted picture sent from
      // this computer ([keptFile]).
      if (keptFile(item, desktop: desktop) != null) ...[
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
        // Computers: the stored file itself, selected in its folder.
        if (desktop)
          MenuAction(
            id: 'reveal',
            icon: Icons.folder_open_rounded,
            label: l.showInFolder,
            run: () => FileActions.reveal(context, item),
          ),
      ],
    ],
    ..._forwardAction(context, [item], l.forward),
    ..._deleteActions(context, item),
  ];
}

/// A picture on iPhone, in the words and order of the photo apps people
/// know (Messages, WhatsApp, Telegram): Copy, Share, Save to Photos,
/// Forward, Delete. Share and Save need the received file in FerryBeam's
/// storage; a picture sent from this phone is already in its photo library.
List<MenuAction> _iPhonePictureActions(BuildContext context, FileItem item) {
  final l = L10n.of(context);
  final received = receivedFile(item) != null;
  return [
    MenuAction(
      id: 'copyImage',
      icon: Icons.copy_rounded,
      label: l.copy,
      run: () => FileActions.copyImage(context, item),
    ),
    if (received) ...[
      MenuAction(
        id: 'openWith',
        icon: Icons.ios_share_rounded,
        label: l.share,
        run: () => FileActions.openWith(context, item),
      ),
      MenuAction(
        id: 'save',
        icon: Icons.download_rounded,
        label: l.saveToPhotos,
        run: () => FileActions.save(context, item),
      ),
    ],
    ..._forwardAction(context, [item], l.forward),
    ..._deleteActions(context, item),
  ];
}

/// "Forward": sends the content of [items] (one message, or the pictures of
/// a grid) as a new message to devices that do not have it. Empty when every
/// other device was already part of the exchange, or a file is not
/// completely on this device.
List<MenuAction> _forwardAction(
  BuildContext context,
  List<TimelineItem> items,
  String label,
) {
  final parties = {
    for (final item in items) ...[
      item.id.author,
      for (final r in item.recipients) r.device,
    ],
  };
  final candidates = [
    for (final m in AppScope.read(context).others)
      if (!parties.contains(m.device.id)) m.device.id,
  ];
  final files = items.whereType<FileItem>();
  final paths = [for (final file in files) ?openableFile(file)?.path];
  if (candidates.isEmpty || paths.length != files.length) return const [];
  return [
    MenuAction(
      id: 'forward',
      icon: Icons.shortcut_rounded,
      label: label,
      run: () async {
        // The user may have moved or deleted a file sent from where it was.
        if (!paths.every((path) => File(path).existsSync())) {
          ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(content: Text(L10n.of(context).errSourceGone)),
          );
          return;
        }
        await sendFromOutside(
          context,
          share: SharedPayload(
            text: items.whereType<TextItem>().firstOrNull?.text,
            paths: paths,
          ),
          confirm: true,
          candidates: candidates,
        );
      },
    ),
  ];
}

/// The two ways to delete one message.
List<MenuAction> _deleteActions(BuildContext context, TimelineItem item) {
  final l = L10n.of(context);
  return [
    MenuAction(
      id: 'delete',
      icon: Icons.delete_outline_rounded,
      label: l.delete,
      destructive: true,
      run: () => _deleteHere(
        context,
        [item.id],
        title: l.deleteHereTitle,
        body: l.deleteHereBody,
      ),
    ),
    MenuAction(
      id: 'deleteEverywhere',
      icon: Icons.delete_sweep_outlined,
      label: l.deleteEverywhere,
      destructive: true,
      run: () => _deleteEverywhere(
        context,
        [item.id],
        title: l.deleteEverywhereTitle,
        body: l.deleteEverywhereBody,
      ),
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
  final ids = [for (final item in items) item.id];
  return [
    ..._forwardAction(context, items, l.picturesForward(items.length)),
    MenuAction(
      id: 'deleteAll',
      icon: Icons.delete_outline_rounded,
      label: l.picturesDelete(items.length),
      destructive: true,
      run: () => _deleteHere(
        context,
        ids,
        title: l.picturesDeleteTitle(items.length),
        body: l.picturesDeleteBody,
      ),
    ),
    MenuAction(
      id: 'deleteAllEverywhere',
      icon: Icons.delete_sweep_outlined,
      label: l.picturesDeleteEverywhere(items.length),
      destructive: true,
      run: () => _deleteEverywhere(
        context,
        ids,
        title: l.picturesDeleteEverywhereTitle(items.length),
        body: l.picturesDeleteEverywhereBody,
      ),
    ),
  ];
}

/// Asks before deleting; true when the user chose "Delete".
Future<bool> _confirmDelete(
  BuildContext context, {
  required String title,
  required String body,
  required Key dialogKey,
  required Key confirmKey,
}) async {
  final l = L10n.of(context);
  final confirmed = await showFbDialog<bool>(
    context: context,
    builder: (context) => FbAlertDialog(
      key: dialogKey,
      title: Text(title),
      content: Text(body),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context, false),
        ),
        FbDialogAction(
          key: confirmKey,
          label: l.delete,
          primary: true,
          destructive: true,
          onPressed: () => Navigator.pop(context, true),
        ),
      ],
    ),
  );
  return confirmed == true;
}

/// "Delete": asks once, then deletes on this device only; the other devices
/// keep theirs.
Future<void> _deleteHere(
  BuildContext context,
  List<ItemId> ids, {
  required String title,
  required String body,
}) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  final confirmed = await _confirmDelete(
    context,
    title: title,
    body: body,
    dialogKey: const ValueKey('delete-here-dialog'),
    confirmKey: const ValueKey('delete-here-confirm'),
  );
  if (!confirmed) return;
  try {
    for (final id in ids) {
      await app.delete(id);
    }
  } on BackendException catch (e) {
    messenger.showSnackBar(
      SnackBar(content: Text(localizedError(l, e.code) ?? l.errGeneric)),
    );
  }
}

/// "Delete from all devices": asks once, then deletes here and on every
/// device the messages were between.
Future<void> _deleteEverywhere(
  BuildContext context,
  List<ItemId> ids, {
  required String title,
  required String body,
}) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  final confirmed = await _confirmDelete(
    context,
    title: title,
    body: body,
    dialogKey: const ValueKey('delete-everywhere-dialog'),
    confirmKey: const ValueKey('delete-everywhere-confirm'),
  );
  if (!confirmed) return;
  try {
    for (final id in ids) {
      await app.deleteEverywhere(id);
    }
  } on BackendException catch (e) {
    messenger.showSnackBar(
      SnackBar(content: Text(localizedError(l, e.code) ?? l.errGeneric)),
    );
  }
}

/// Copies the whole text and says so.
Future<void> copyEntryText(BuildContext context, TextItem item) async {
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
