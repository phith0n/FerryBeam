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
import 'selection.dart';
import 'send_to.dart';

/// What a message offers besides its main action (a tap opens a file) and
/// the answers a transfer is waiting for, which stay on the message itself.
/// One list for the message's "…" menu and for the picture viewer's menu;
/// [showActionMenu] decides how it looks. Deleting comes in two, both asked
/// first: "Delete" takes it off this device only, "Delete from all devices"
/// off every device it was between.
///
/// "Select" picks the message to delete or forward several together, in a
/// conversation only ([SelectionScope]). [grid]: the pictures [item] is shown
/// with in one grid, which is picked as a whole.
List<MenuAction> entryActions(
  BuildContext context,
  TimelineItem item, {
  List<FileItem>? grid,
}) {
  final l = L10n.of(context);
  final desktop = AppScope.platformOf(context).isDesktop;
  if (item is FileItem &&
      useCupertino(context) &&
      isImageFile(item.name, item.mime) &&
      viewablePath(item) != null) {
    return _iPhonePictureActions(context, item, grid);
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
    ..._selectAction(context, grid ?? [item]),
    ..._forwardAction(context, [item], l.forward),
    ...deleteActions(context, [item]),
  ];
}

/// A picture on iPhone, in the words and order of the photo apps people
/// know (Messages, WhatsApp, Telegram): Copy, Share, Save to Photos,
/// Select, Forward, Delete. Share and Save need the received file in
/// FerryBeam's storage; a picture sent from this phone is already in its
/// photo library.
List<MenuAction> _iPhonePictureActions(
  BuildContext context,
  FileItem item,
  List<FileItem>? grid,
) {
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
    ..._selectAction(context, grid ?? [item]),
    ..._forwardAction(context, [item], l.forward),
    ...deleteActions(context, [item]),
  ];
}

/// "Select": starts picking messages, with the row showing [items] picked.
/// Empty outside a conversation.
List<MenuAction> _selectAction(BuildContext context, List<TimelineItem> items) {
  final selection = SelectionScope.maybeRead(context);
  return [
    if (selection != null)
      MenuAction(
        id: 'select',
        icon: Icons.check_circle_outline_rounded,
        label: L10n.of(context).select,
        run: () async => selection.start(items),
      ),
  ];
}

/// "Forward" for one message, or the pictures of a grid ([items]); empty
/// when it does not apply ([forwarder]).
List<MenuAction> _forwardAction(
  BuildContext context,
  List<TimelineItem> items,
  String label,
) {
  final forward = forwarder(context, [items]);
  return [
    if (forward != null)
      MenuAction(
        id: 'forward',
        icon: Icons.shortcut_rounded,
        label: label,
        run: forward,
      ),
  ];
}

/// Sends the content of [units] (each one a message, or the pictures of a
/// grid) as new messages, in that order, to devices that have none of them.
/// `onConfirmed` is called once the user has pressed Send, before anything
/// is sent. Null when every other device was already part of one of the
/// exchanges, or a file is not completely on this device.
Future<void> Function({VoidCallback? onConfirmed})? forwarder(
  BuildContext context,
  List<List<TimelineItem>> units,
) {
  final items = units.expand((unit) => unit);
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
  if (items.isEmpty || candidates.isEmpty) return null;
  if (items.whereType<FileItem>().any((f) => openableFile(f) == null)) {
    return null;
  }
  final parts = [
    for (final unit in units)
      SharedPayload(
        text: unit.whereType<TextItem>().firstOrNull?.text,
        paths: [
          for (final file in unit.whereType<FileItem>())
            ?openableFile(file)?.path,
        ],
      ),
  ];
  return ({onConfirmed}) async {
    // The user may have moved or deleted a file sent from where it was.
    if (!parts.every((p) => p.paths.every((f) => File(f).existsSync()))) {
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(SnackBar(content: Text(L10n.of(context).errSourceGone)));
      return;
    }
    await forwardMessages(
      context,
      parts: parts,
      candidates: candidates,
      onConfirmed: onConfirmed,
    );
  };
}

/// The two ways to delete [items]: one message, or the ones selected.
/// [onConfirmed]: called once the user has said yes, before anything is
/// deleted.
List<MenuAction> deleteActions(
  BuildContext context,
  List<TimelineItem> items, {
  VoidCallback? onConfirmed,
}) {
  final l = L10n.of(context);
  final ids = [for (final item in items) item.id];
  final one = ids.length == 1;
  return [
    MenuAction(
      id: 'delete',
      icon: Icons.delete_outline_rounded,
      label: l.delete,
      destructive: true,
      run: () => _deleteHere(
        context,
        ids,
        title: one ? l.deleteHereTitle : l.messagesDeleteTitle(ids.length),
        body: one ? l.deleteHereBody : l.picturesDeleteBody,
        onConfirmed: onConfirmed,
      ),
    ),
    MenuAction(
      id: 'deleteEverywhere',
      icon: Icons.delete_sweep_outlined,
      label: l.deleteEverywhere,
      destructive: true,
      run: () => _deleteEverywhere(
        context,
        ids,
        title: one
            ? l.deleteEverywhereTitle
            : l.messagesDeleteEverywhereTitle(ids.length),
        body: one ? l.deleteEverywhereBody : l.picturesDeleteEverywhereBody,
        onConfirmed: onConfirmed,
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
    ..._selectAction(context, items),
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
  VoidCallback? onConfirmed,
}) async {
  final delete = AppScope.read(context).delete;
  final messenger = ScaffoldMessenger.of(context);
  final l = L10n.of(context);
  final confirmed = await _confirmDelete(
    context,
    title: title,
    body: body,
    dialogKey: const ValueKey('delete-here-dialog'),
    confirmKey: const ValueKey('delete-here-confirm'),
  );
  if (!confirmed) return;
  onConfirmed?.call();
  await _deleteEach(ids, delete, messenger, l);
}

/// "Delete from all devices": asks once, then deletes here and on every
/// device the messages were between.
Future<void> _deleteEverywhere(
  BuildContext context,
  List<ItemId> ids, {
  required String title,
  required String body,
  VoidCallback? onConfirmed,
}) async {
  final delete = AppScope.read(context).deleteEverywhere;
  final messenger = ScaffoldMessenger.of(context);
  final l = L10n.of(context);
  final confirmed = await _confirmDelete(
    context,
    title: title,
    body: body,
    dialogKey: const ValueKey('delete-everywhere-dialog'),
    confirmKey: const ValueKey('delete-everywhere-confirm'),
  );
  if (!confirmed) return;
  onConfirmed?.call();
  await _deleteEach(ids, delete, messenger, l);
}

/// Deletes [ids] one after the other; stops and says so at the first that
/// fails. One of several that is gone already (deleted on another device
/// meanwhile) is no failure.
Future<void> _deleteEach(
  List<ItemId> ids,
  Future<void> Function(ItemId id) delete,
  ScaffoldMessengerState messenger,
  L10n l,
) async {
  for (final id in ids) {
    try {
      await delete(id);
    } on BackendException catch (e) {
      if (e.code == 'not_found' && ids.length > 1) continue;
      messenger.showSnackBar(
        SnackBar(content: Text(localizedError(l, e.code) ?? l.errGeneric)),
      );
      return;
    }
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
