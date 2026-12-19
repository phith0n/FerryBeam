import 'package:cupertino_ui/cupertino_ui.dart'
    show
        CupertinoActionSheet,
        CupertinoActionSheetAction,
        CupertinoContextMenuAction,
        showCupertinoModalPopup;
import 'package:material_ui/material_ui.dart';

import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import 'adaptive.dart';

/// One thing an action menu offers.
class MenuAction {
  const MenuAction({
    required this.id,
    required this.icon,
    required this.label,
    required this.run,
    this.color,
    this.destructive = false,
  });

  /// Stable name; the item's key is `menu-<id>` (tests find it by that).
  final String id;
  final IconData icon;
  final String label;

  /// For an action that takes something away for good (removing a
  /// device); null for the usual ink.
  final Color? color;

  /// Takes something away for good (deleting from every device): red in
  /// iPhone menus, as iOS shows such actions.
  final bool destructive;

  /// Runs after the menu has closed, if the widget that opened it is still
  /// there.
  final Future<void> Function() run;
}

/// Shows [actions] the way the platform expects, then runs the chosen one:
///
/// * Computers: a plain menu at [anchor] (global coordinates: the pointer
///   for a right-click, the button for "…"). It appears and disappears at
///   once, like every context menu on Windows and macOS.
/// * Android: a sheet that slides up from the bottom, with large rows and a
///   Cancel row; a tap outside or a swipe down closes it.
/// * iPhone: the iOS action sheet (also from the bottom, with Cancel apart).
///
/// Chosen by platform, not by window width: a narrow window on a computer
/// still has a mouse.
Future<void> showActionMenu(
  BuildContext context, {
  required Rect anchor,
  required List<MenuAction> actions,
}) async {
  if (actions.isEmpty) return;
  final String? chosen;
  if (AppScope.platformOf(context).isDesktop) {
    final overlay =
        Overlay.of(context).context.findRenderObject()! as RenderBox;
    final local = Rect.fromPoints(
      overlay.globalToLocal(anchor.topLeft),
      overlay.globalToLocal(anchor.bottomRight),
    );
    chosen = await showMenu<String>(
      context: context,
      position: RelativeRect.fromRect(local, Offset.zero & overlay.size),
      popUpAnimationStyle: AnimationStyle.noAnimation,
      items: [
        for (final action in actions)
          PopupMenuItem(
            key: ValueKey('menu-${action.id}'),
            value: action.id,
            height: 40,
            child: Row(
              children: [
                Icon(action.icon, size: 18, color: action.color),
                const SizedBox(width: 12),
                Flexible(
                  child: Text(
                    action.label,
                    style: TextStyle(color: action.color),
                  ),
                ),
              ],
            ),
          ),
      ],
    );
  } else if (useCupertino(context)) {
    chosen = await showCupertinoModalPopup<String>(
      context: context,
      builder: (context) => CupertinoActionSheet(
        actions: [
          for (final action in actions)
            CupertinoActionSheetAction(
              key: ValueKey('menu-${action.id}'),
              isDestructiveAction: action.destructive,
              onPressed: () => Navigator.pop(context, action.id),
              child: Text(action.label),
            ),
        ],
        cancelButton: CupertinoActionSheetAction(
          key: const ValueKey('menu-cancel'),
          isDefaultAction: true,
          onPressed: () => Navigator.pop(context),
          child: Text(L10n.of(context).cancel),
        ),
      ),
    );
  } else {
    chosen = await showModalBottomSheet<String>(
      context: context,
      useRootNavigator: true,
      useSafeArea: true,
      showDragHandle: true,
      // Quick, like the share sheets people know; closing is quicker still.
      sheetAnimationStyle: const AnimationStyle(
        duration: Duration(milliseconds: 200),
        reverseDuration: Duration(milliseconds: 150),
      ),
      builder: (context) => _ActionSheet(actions: actions),
    );
  }
  // The entry may have gone meanwhile (deleted on another device).
  if (chosen == null || !context.mounted) return;
  for (final action in actions) {
    if (action.id == chosen) return action.run();
  }
}

/// [actions] as the rows of an iOS context menu (the one under a picture
/// lifted by a long press). The menu closes first, then the action runs.
List<Widget> contextMenuActions(
  BuildContext context,
  List<MenuAction> actions,
) => [
  for (final action in actions)
    CupertinoContextMenuAction(
      key: ValueKey('menu-${action.id}'),
      isDestructiveAction: action.destructive,
      trailingIcon: action.icon,
      onPressed: () {
        Navigator.of(context, rootNavigator: true).pop();
        if (context.mounted) action.run();
      },
      child: Text(action.label),
    ),
];

/// The global rectangle of [context]'s widget, for [showActionMenu].
Rect globalRectOf(BuildContext context) {
  final box = context.findRenderObject()! as RenderBox;
  return box.localToGlobal(Offset.zero) & box.size;
}

class _ActionSheet extends StatelessWidget {
  const _ActionSheet({required this.actions});

  final List<MenuAction> actions;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    return SingleChildScrollView(
      padding: const EdgeInsets.only(bottom: 8),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (final action in actions)
            ListTile(
              key: ValueKey('menu-${action.id}'),
              minTileHeight: 56,
              leading: Icon(action.icon, color: action.color ?? c.ink),
              title: Text(action.label, style: TextStyle(color: action.color)),
              onTap: () => Navigator.pop(context, action.id),
            ),
          Divider(height: 9, color: c.line),
          ListTile(
            key: const ValueKey('menu-cancel'),
            minTileHeight: 56,
            title: Text(
              l.cancel,
              textAlign: TextAlign.center,
              style: TextStyle(color: c.inkSoft),
            ),
            onTap: () => Navigator.pop(context),
          ),
        ],
      ),
    );
  }
}
