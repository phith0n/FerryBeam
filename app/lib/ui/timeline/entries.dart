import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../backend/connection_choice.dart';
import '../../l10n/gen/l10n.dart';
import '../../state/app_controller.dart';
import '../../theme/theme.dart';
import '../files/file_actions.dart';
import '../files/file_kind.dart';
import '../files/safe_image.dart';
import '../format.dart';
import '../scope.dart';
import '../shell.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';

/// One timeline entry with its "who and when" line.
///
/// The timeline is a ledger shared by the user's own devices, not a
/// conversation, so entries are not split into left and right. What differs
/// is the surface: things that *arrived* sit on paper, things sent from this
/// device are outlined. Arrivals are what the user came to pick up.
class TimelineEntry extends StatelessWidget {
  const TimelineEntry({super.key, required this.item, required this.showMeta});

  final TimelineItem item;

  /// False for an entry that directly follows one from the same device.
  final bool showMeta;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final mine = app.isSelf(item.id.author);
    final body = switch (item) {
      TextItem() => TextEntryCard(item: item as TextItem, mine: mine),
      FileItem() => FileEntryCard(item: item as FileItem, mine: mine),
    };

    if (context.isWide) {
      return Padding(
        padding: EdgeInsets.only(top: showMeta ? 14 : 6),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              width: 148,
              child: showMeta
                  ? Padding(
                      padding: const EdgeInsets.only(top: 10, right: 16),
                      child: _Meta(item: item, mine: mine, stacked: true),
                    )
                  : null,
            ),
            Flexible(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 620),
                child: body,
              ),
            ),
          ],
        ),
      );
    }
    return Padding(
      padding: EdgeInsets.only(top: showMeta ? 16 : 6),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (showMeta)
            Padding(
              padding: const EdgeInsets.only(left: 2, bottom: 6),
              child: _Meta(item: item, mine: mine, stacked: false),
            ),
          body,
        ],
      ),
    );
  }
}

class _Meta extends StatelessWidget {
  const _Meta({required this.item, required this.mine, required this.stacked});

  final TimelineItem item;
  final bool mine;
  final bool stacked;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final c = context.fb;
    final device = app.deviceOf(item.id.author);
    final name = mine ? l.thisDevice : (device?.name ?? l.removedDevice);
    final time = formatClock(
      item.timestamp,
      Localizations.localeOf(context).toLanguageTag(),
    );
    final who = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (device != null) ...[
          PlatformIcon(device.platform, size: 14, color: c.inkSoft),
          const SizedBox(width: 6),
        ],
        Flexible(
          child: Text(
            name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: context.text.labelMedium!.copyWith(
              color: mine ? c.inkSoft : c.ink,
            ),
          ),
        ),
      ],
    );
    final when = Text(
      time,
      style: context.text.labelSmall!.copyWith(
        color: c.inkFaint,
        fontFeatures: const [FontFeature.tabularFigures()],
      ),
    );
    if (stacked) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [who, const SizedBox(height: 3), when],
      );
    }
    return Row(
      children: [
        Flexible(child: who),
        const SizedBox(width: 8),
        when,
      ],
    );
  }
}

BoxDecoration _entryDecoration(BuildContext context, {required bool mine}) {
  final c = context.fb;
  return BoxDecoration(
    color: mine ? Colors.transparent : c.paper,
    borderRadius: BorderRadius.circular(FbShape.entry),
    border: Border.all(color: mine ? c.line : c.paper),
  );
}

Future<bool> _confirmDelete(BuildContext context) async {
  final l = L10n.of(context);
  final result = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      title: Text(l.deleteTitle),
      content: Text(l.deleteBody),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context, false),
          child: Text(l.cancel),
        ),
        FilledButton(
          onPressed: () => Navigator.pop(context, true),
          child: Text(l.delete),
        ),
      ],
    ),
  );
  return result ?? false;
}

/// What the context menu of an entry offers.
enum _EntryAction { copy, save, openWith, reveal, delete }

/// The context menu of a timeline entry: right-click with a mouse (any
/// platform), long-press with a finger. It holds everything the entry can
/// do besides its main action (a tap opens a file) and the answers a
/// transfer is waiting for, which stay on the entry itself.
class _EntryContextMenu extends StatefulWidget {
  const _EntryContextMenu({
    required this.item,
    required this.child,
    this.onCopy,
    this.onSecondaryDown,
  });

  final TimelineItem item;
  final Widget child;

  /// Texts: copy. Null for files.
  final VoidCallback? onCopy;

  /// Called when the right button goes down, before anything under the
  /// pointer reacts to the click.
  final VoidCallback? onSecondaryDown;

  @override
  State<_EntryContextMenu> createState() => _EntryContextMenuState();
}

class _EntryContextMenuState extends State<_EntryContextMenu> {
  Offset? _secondaryDown;
  bool _open = false;

  /// Received into FerryBeam's storage: save, open with.
  bool get _received {
    final item = widget.item;
    return item is FileItem && receivedFile(item) != null;
  }

  /// A file an older version saved to the Downloads folder: it is the
  /// user's already, so only point at it (computers).
  String? _legacyPath(bool desktop) {
    final item = widget.item;
    if (!desktop || item is! FileItem) return null;
    if (item.state != FileState.done || item.internal) return null;
    return item.localPath;
  }

  List<PopupMenuEntry<_EntryAction>> _entries(BuildContext context) {
    final l = L10n.of(context);
    final desktop = AppScope.platformOf(context).isDesktop;
    PopupMenuItem<_EntryAction> entry(
      _EntryAction action,
      IconData icon,
      String label,
    ) => PopupMenuItem(
      key: ValueKey('entry-menu-${action.name}'),
      value: action,
      height: 44,
      child: Row(
        children: [
          Icon(icon, size: 18),
          const SizedBox(width: 12),
          Flexible(child: Text(label)),
        ],
      ),
    );
    return [
      if (widget.onCopy != null)
        entry(_EntryAction.copy, Icons.copy_rounded, l.copy),
      if (_received) ...[
        entry(
          _EntryAction.save,
          desktop ? Icons.save_alt_rounded : Icons.download_rounded,
          desktop ? l.fileSaveAs : l.fileSave,
        ),
        entry(_EntryAction.openWith, Icons.open_in_new_rounded, l.fileOpenWith),
      ],
      if (_legacyPath(desktop) != null)
        entry(_EntryAction.reveal, Icons.folder_open_rounded, l.showInFolder),
      entry(_EntryAction.delete, Icons.delete_outline_rounded, l.delete),
    ];
  }

  Future<void> _show(Offset globalPosition) async {
    if (_open) return;
    final overlay =
        Overlay.of(context).context.findRenderObject()! as RenderBox;
    var at = globalPosition;
    if (at == Offset.zero) {
      // Opened by an accessibility action, which has no position: near the
      // entry's top-left corner.
      final box = context.findRenderObject()! as RenderBox;
      at = box.localToGlobal(const Offset(24, 24));
    }
    final local = overlay.globalToLocal(at);
    _open = true;
    final action = await showMenu<_EntryAction>(
      context: context,
      position: RelativeRect.fromRect(
        Rect.fromLTWH(local.dx, local.dy, 0, 0),
        Offset.zero & overlay.size,
      ),
      items: _entries(context),
    );
    _open = false;
    if (action == null || !mounted) return;
    await _run(action);
  }

  Future<void> _run(_EntryAction action) async {
    final item = widget.item;
    final platform = AppScope.platformOf(context);
    switch (action) {
      case _EntryAction.copy:
        widget.onCopy?.call();
      case _EntryAction.save:
        if (item is FileItem) await FileActions.save(context, item);
      case _EntryAction.openWith:
        if (item is FileItem) await FileActions.openWith(context, item);
      case _EntryAction.reveal:
        final path = _legacyPath(platform.isDesktop);
        if (path != null) await platform.reveal(path);
      case _EntryAction.delete:
        final app = AppScope.read(context);
        if (await _confirmDelete(context)) await app.delete(item.id);
    }
  }

  @override
  Widget build(BuildContext context) {
    final android = AppScope.platformOf(context).isAndroid;
    return Listener(
      // A raw listener, not a gesture: selectable text below also takes
      // part in right-clicks and would win the gesture arena.
      onPointerDown: (event) {
        if (event.kind == PointerDeviceKind.mouse &&
            event.buttons & kSecondaryMouseButton != 0) {
          _secondaryDown = event.position;
          widget.onSecondaryDown?.call();
        } else {
          _secondaryDown = null;
        }
      },
      onPointerUp: (event) {
        final down = _secondaryDown;
        _secondaryDown = null;
        if (down == null || (event.position - down).distance > kTouchSlop) {
          return;
        }
        _show(event.position);
      },
      onPointerCancel: (_) => _secondaryDown = null,
      child: GestureDetector(
        // Long-press is the touch way in; a mouse right-clicks (and a held
        // mouse button on a file starts dragging it out).
        supportedDevices: const {
          PointerDeviceKind.touch,
          PointerDeviceKind.stylus,
          PointerDeviceKind.invertedStylus,
          PointerDeviceKind.unknown,
        },
        onLongPressStart: (details) {
          if (android) {
            HapticFeedback.vibrate();
          } else {
            HapticFeedback.mediumImpact();
          }
          _show(details.globalPosition);
        },
        child: widget.child,
      ),
    );
  }
}

class TextEntryCard extends StatefulWidget {
  const TextEntryCard({super.key, required this.item, required this.mine});

  final TextItem item;
  final bool mine;

  @override
  State<TextEntryCard> createState() => _TextEntryCardState();
}

class _TextEntryCardState extends State<TextEntryCard> {
  /// What is selected in the text (computers), and what was selected when
  /// the right button went down: "Copy" copies that part, or all of it.
  TextSelection? _selection;
  TextSelection? _selectionAtMenu;

  String get _toCopy {
    final text = widget.item.text;
    final s = _selectionAtMenu;
    if (s == null || !s.isValid || s.isCollapsed || s.end > text.length) {
      return text;
    }
    return s.textInside(text);
  }

  Future<void> _copy() async {
    final l = L10n.of(context);
    final messenger = ScaffoldMessenger.of(context);
    final text = _toCopy;
    _selectionAtMenu = null;
    await AppScope.platformOf(context).copyText(text);
    messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(
        SnackBar(
          content: Text(l.copied),
          duration: const Duration(milliseconds: 1400),
        ),
      );
  }

  @override
  Widget build(BuildContext context) {
    final desktop = AppScope.platformOf(context).isDesktop;
    final style = context.text.bodyLarge!.copyWith(fontSize: 15, height: 1.5);
    final item = widget.item;
    return _EntryContextMenu(
      item: item,
      onCopy: _copy,
      onSecondaryDown: () => _selectionAtMenu = _selection,
      child: Container(
        key: ValueKey('text-${item.id.author}-${item.id.seq}'),
        width: double.infinity,
        decoration: _entryDecoration(context, mine: widget.mine),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
        child: desktop
            ? SelectableText(
                item.text,
                style: style,
                // The entry's own menu replaces the text's menu.
                contextMenuBuilder: null,
                onSelectionChanged: (selection, _) => _selection = selection,
              )
            : Text(item.text, style: style),
      ),
    );
  }
}

class FileEntryCard extends StatelessWidget {
  const FileEntryCard({super.key, required this.item, required this.mine});

  final FileItem item;
  final bool mine;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final platform = AppScope.platformOf(context);
    final asking = item.state == FileState.awaitingRelayConfirm;
    final broken =
        item.state == FileState.sourceUnavailable ||
        item.state == FileState.failed;
    final image = isImageFile(item.name, item.mime);
    final path = viewablePath(item);
    final received = receivedFile(item) != null;
    // Pictures open in FerryBeam's viewer (also ones sent from here);
    // other files only when received, in the system's viewer.
    final openable = (image && path != null) || received;
    final thumbnail = image && path != null && item.size <= maxDecodeBytes;

    final row = Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          width: 38,
          height: 38,
          decoration: BoxDecoration(
            color: mine ? c.raised.withValues(alpha: 0.6) : c.fog,
            borderRadius: BorderRadius.circular(FbShape.control),
          ),
          child: Icon(
            fileIconData(item.mime, item.name),
            size: 20,
            color: broken ? c.inkFaint : c.inkSoft,
          ),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.only(top: 1),
                child: Text(
                  item.displayName,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: context.text.titleSmall!.copyWith(
                    color: broken ? c.inkSoft : c.ink,
                  ),
                ),
              ),
              const SizedBox(height: 3),
              _FileStatus(item: item),
            ],
          ),
        ),
      ],
    );

    final radius = BorderRadius.circular(FbShape.entry);
    Widget card = Container(
      decoration: _entryDecoration(context, mine: mine).copyWith(
        border: asking ? Border.all(color: c.relay, width: 1.2) : null,
      ),
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          key: ValueKey('file-${item.id.author}-${item.id.seq}'),
          borderRadius: radius,
          onTap: openable ? () => FileActions.open(context, item) : null,
          mouseCursor: fbClickCursor,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
            child: thumbnail
                ? Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Padding(
                        padding: const EdgeInsets.only(bottom: 10),
                        child: _Thumbnail(path: path, name: item.displayName),
                      ),
                      row,
                    ],
                  )
                : row,
          ),
        ),
      ),
    );
    if (received && platform.canDragOut) {
      card = _DragOutSource(item: item, child: card);
    }
    return _EntryContextMenu(item: item, child: card);
  }
}

/// A picture's preview on its card, decoded small by Flutter itself. Falls
/// back to nothing (the icon row stays) when the format is not readable.
class _Thumbnail extends StatelessWidget {
  const _Thumbnail({required this.path, required this.name});

  final String path;
  final String name;

  static const _width = 280.0;
  static const _height = 180.0;

  @override
  Widget build(BuildContext context) {
    final ratio = MediaQuery.devicePixelRatioOf(context);
    return ClipRRect(
      borderRadius: BorderRadius.circular(FbShape.control),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: _width, maxHeight: _height),
        child: SafeImage(
          key: const ValueKey('thumbnail'),
          path: path,
          width: _width,
          height: _height,
          fit: BoxFit.cover,
          cacheWidth: (_width * ratio * 1.5).round(),
          semanticLabel: name,
          fallback: const SizedBox.shrink(),
        ),
      ),
    );
  }
}

/// Computers: dragging a received file with the mouse takes a copy of it
/// out of the window, to the desktop or a folder. The drag itself is run by
/// the system (`dragOut`), which needs the mouse button still down.
class _DragOutSource extends StatefulWidget {
  const _DragOutSource({required this.item, required this.child});

  final FileItem item;
  final Widget child;

  @override
  State<_DragOutSource> createState() => _DragOutSourceState();
}

class _DragOutSourceState extends State<_DragOutSource> {
  Offset? _down;
  bool _started = false;

  @override
  Widget build(BuildContext context) {
    return Listener(
      onPointerDown: (event) {
        if (event.kind == PointerDeviceKind.mouse &&
            event.buttons == kPrimaryMouseButton) {
          _down = event.position;
          _started = false;
        }
      },
      onPointerMove: (event) {
        final down = _down;
        if (down == null || _started) return;
        if ((event.position - down).distance < 8) return;
        _started = true;
        _down = null;
        FileActions.dragOut(context, widget.item);
      },
      onPointerUp: (_) => _down = null,
      onPointerCancel: (_) => _down = null,
      child: MouseRegion(cursor: SystemMouseCursors.click, child: widget.child),
    );
  }
}

/// Everything below the file name: one line of state, a bar when bytes are
/// moving or waiting, and the actions that state allows.
class _FileStatus extends StatelessWidget {
  const _FileStatus({required this.item});

  final FileItem item;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.read(context);
    final small = context.text.bodySmall!;
    final size = formatBytes(item.size);
    final author = AppScope.of(context).deviceOf(item.id.author);
    final authorName = author?.name ?? l.removedDevice;

    Widget line(String text, {Color? color}) =>
        Text(text, style: small.copyWith(color: color ?? c.inkSoft));

    Widget actions(List<Widget> children) => Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Wrap(spacing: 8, runSpacing: 6, children: children),
    );

    ButtonStyle compact(ButtonStyle? base) =>
        (base ?? const ButtonStyle()).copyWith(
          minimumSize: const WidgetStatePropertyAll(Size(0, 34)),
          padding: const WidgetStatePropertyAll(
            EdgeInsets.symmetric(horizontal: 12, vertical: 8),
          ),
        );

    switch (item.state) {
      case FileState.remote:
        final partial = item.received > 0;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            line(
              partial
                  ? l.filePartial(formatProgressBytes(item.received, item.size))
                  : size,
            ),
            actions([
              OutlinedButton.icon(
                style: compact(null),
                onPressed: () => app.download(item.id),
                icon: const Icon(Icons.arrow_downward_rounded, size: 16),
                label: Text(partial ? l.resume : l.download),
              ),
            ]),
          ],
        );

      case FileState.queued:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _Bar(item: item, color: c.offline, indeterminate: false),
            const SizedBox(height: 6),
            Row(
              children: [
                const RouteGlyph(PeerConnection.offline, width: 24),
                const SizedBox(width: 6),
                Expanded(child: line(l.fileWaitingFor(authorName))),
              ],
            ),
            actions([
              TextButton(
                style: compact(null),
                onPressed: () => app.cancel(item.id),
                child: Text(l.cancel),
              ),
            ]),
          ],
        );

      case FileState.transferring:
        final via = item.via ?? PeerConnection.direct;
        final remaining = formatRemaining(
          l,
          item.size - item.received,
          item.bytesPerSecond,
        );
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const SizedBox(height: 4),
            Row(
              children: [
                Expanded(
                  child: _Bar(item: item, color: c.route(via)),
                ),
                const SizedBox(width: 4),
                IconButton(
                  tooltip: l.cancel,
                  onPressed: () => app.cancel(item.id),
                  icon: const Icon(Icons.close_rounded, size: 16),
                  style: IconButton.styleFrom(
                    minimumSize: const Size(28, 28),
                    padding: EdgeInsets.zero,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  ),
                ),
              ],
            ),
            const SizedBox(height: 2),
            Wrap(
              spacing: 12,
              runSpacing: 2,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                RouteBadge(via, dense: true),
                Text(
                  formatProgressBytes(item.received, item.size),
                  style: small.copyWith(
                    color: c.ink,
                    fontFeatures: const [FontFeature.tabularFigures()],
                  ),
                ),
                if (item.bytesPerSecond > 0)
                  Text(
                    formatRate(item.bytesPerSecond),
                    style: small.copyWith(
                      fontFeatures: const [FontFeature.tabularFigures()],
                    ),
                  ),
                if (remaining != null && via != PeerConnection.relay)
                  Text(remaining, style: small),
              ],
            ),
            // On the slow line: say so, how long, and what would help.
            if (via == PeerConnection.relay) ...[
              const SizedBox(height: 4),
              line(
                item.bytesPerSecond > 0
                    ? l.fileSlowEta(
                        formatEta(
                          l,
                          item.size - item.received,
                          item.bytesPerSecond,
                        ),
                      )
                    : l.fileSlowLong,
              ),
            ],
          ],
        );

      case FileState.awaitingRelayConfirm:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (item.received > 0) ...[
              const SizedBox(height: 4),
              _Bar(item: item, color: c.relay, paused: true),
              const SizedBox(height: 4),
            ],
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Padding(
                  padding: EdgeInsets.only(top: 3),
                  child: RouteGlyph(PeerConnection.relay, width: 24),
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    l.fileSlowQuestion(
                      authorName,
                      size,
                      formatEta(
                        l,
                        item.size - item.received,
                        app.lastRelayRate ?? 0,
                      ),
                    ),
                    style: small.copyWith(color: c.ink),
                  ),
                ),
              ],
            ),
            actions([
              FilledButton(
                style: compact(
                  FilledButton.styleFrom(
                    backgroundColor: c.relay,
                    foregroundColor: c.paper,
                  ),
                ),
                onPressed: () => app.confirmRelay(item.id, allow: true),
                child: Text(l.useRelay),
              ),
              OutlinedButton(
                style: compact(null),
                onPressed: () => app.confirmRelay(item.id, allow: false),
                child: Text(l.waitForDirect),
              ),
              TextButton(
                style: compact(null),
                onPressed: () => AppShell.openSettings(context),
                child: Text(l.changeSetting),
              ),
            ]),
          ],
        );

      case FileState.awaitingDirect:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const SizedBox(height: 4),
            _Bar(item: item, color: c.relay, paused: true),
            const SizedBox(height: 6),
            Row(
              children: [
                const RouteGlyph(PeerConnection.relay, width: 24),
                const SizedBox(width: 6),
                Expanded(child: line(_waitingText(l, app, item))),
              ],
            ),
            actions([
              TextButton(
                style: compact(null),
                onPressed: () => app.cancel(item.id),
                child: Text(l.cancel),
              ),
              TextButton(
                style: compact(null),
                onPressed: () => AppShell.openSettings(context),
                child: Text(l.changeSetting),
              ),
            ]),
          ],
        );

      case FileState.done:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Save, open with, show in folder: in the entry's menu.
            Row(
              children: [
                Icon(Icons.check_rounded, size: 14, color: c.direct),
                const SizedBox(width: 4),
                Flexible(child: line(l.fileSaved(size))),
              ],
            ),
          ],
        );

      case FileState.local:
        return line(l.fileSentFromHere(size));

      case FileState.sourceUnavailable:
        return Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 1),
              child: Icon(Icons.link_off_rounded, size: 14, color: c.danger),
            ),
            const SizedBox(width: 5),
            Expanded(child: line(l.fileSourceGone(authorName))),
          ],
        );

      case FileState.failed:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            line(fileFailureText(l, item.error), color: c.danger),
            // Too large never succeeds; everything else can be retried.
            if (item.error != 'too_large')
              actions([
                OutlinedButton(
                  style: compact(null),
                  onPressed: () => app.download(item.id),
                  child: Text(l.retry),
                ),
              ]),
          ],
        );
    }
  }
}

/// Why a file waits for a faster line, in the user's terms: their own
/// "never over the slow line" setting, the automatic size limit for the
/// slow line, or a plain wait (their own one-off answer, or the sender's
/// setting).
String _waitingText(L10n l, AppController app, FileItem item) {
  final view = app.connection;
  if (view?.rule == SlowLineRule.directOnly) return l.fileWaitingFasterSetting;
  final limit = app.relayFileLimitBytes;
  if (view?.rule == SlowLineRule.auto && limit != null && item.size > limit) {
    return l.fileTooLargeForSlowLine;
  }
  return l.fileWaitingFaster;
}

/// Progress bar whose colour is the path the bytes are on.
class _Bar extends StatelessWidget {
  const _Bar({
    required this.item,
    required this.color,
    this.paused = false,
    this.indeterminate = false,
  });

  final FileItem item;
  final Color color;
  final bool paused;
  final bool indeterminate;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Semantics(
      label: '${(item.progress * 100).round()}%',
      child: ClipRRect(
        borderRadius: BorderRadius.circular(3),
        child: SizedBox(
          height: 6,
          child: Stack(
            fit: StackFit.expand,
            children: [
              ColoredBox(color: c.raised),
              FractionallySizedBox(
                alignment: Alignment.centerLeft,
                widthFactor: item.progress,
                child: ColoredBox(
                  color: paused ? color.withValues(alpha: 0.45) : color,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
