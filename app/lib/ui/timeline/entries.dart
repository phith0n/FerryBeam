import 'package:cupertino_ui/cupertino_ui.dart' show CupertinoContextMenu;
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../backend/connection_choice.dart';
import '../../l10n/gen/l10n.dart';
import '../../state/app_controller.dart';
import '../../theme/theme.dart';
import '../files/file_actions.dart';
import '../files/file_kind.dart';
import '../files/image_viewer.dart';
import '../files/safe_image.dart';
import '../format.dart';
import '../scope.dart';
import '../shell.dart';
import '../widgets/action_menu.dart';
import '../widgets/adaptive.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';
import 'entry_actions.dart';

/// Pictures shown on their own (no file card) are at most this large, so
/// a tall photo does not fill the screen.
const _pictureMaxWidth = 260.0;
const _pictureMaxHeight = 320.0;

/// File cards keep one width, wide enough for the transfer buttons.
const _fileCardWidth = 360.0;

/// A picture this device has the bytes for and may decode: shown as the
/// picture itself. Anything else (still on its way, failed, too large) is a
/// file card with its state.
bool showsAsPicture(TimelineItem item) =>
    item is FileItem &&
    isImageFile(item.name, item.mime) &&
    viewablePath(item) != null &&
    item.size <= maxDecodeBytes;

/// The widest a bubble may be in a row [width] wide, leaving room for the
/// "…" button and some air on the other side, like chat apps.
double _bubbleMax(double width) =>
    (width * (width < 500 ? 0.78 : 0.7)).clamp(0.0, 560.0);

/// One row of the timeline: what one device sent, as a bubble.
///
/// Like a chat with yourself: what this device sent is on the right on a
/// blue tint; what the other devices sent is on the left on paper, under
/// the device's name. Rows from one device a few minutes apart are grouped:
/// only the first shows the name and time ([showMeta]). The "…" button
/// sits beside the bubble, on the side facing the middle.
class TimelineEntry extends StatelessWidget {
  const TimelineEntry({super.key, required this.item, required this.showMeta});

  final TimelineItem item;

  /// False for an entry that directly follows one from the same device.
  final bool showMeta;

  @override
  Widget build(BuildContext context) {
    final mine = AppScope.of(context).isSelf(item.id.author);
    return _EntryRow(
      item: item,
      mine: mine,
      showMeta: showMeta,
      more: _MoreButton(
        key: ValueKey('more-${item.id.author}-${item.id.seq}'),
        actions: () => entryActions(context, item),
      ),
      bubble: (maxWidth) => switch (item) {
        TextItem() => TextEntryCard(item: item as TextItem, mine: mine),
        final FileItem file when showsAsPicture(file) => PictureBubble(
          item: file,
          mine: mine,
          maxWidth: maxWidth,
        ),
        FileItem() => SizedBox(
          width: maxWidth < _fileCardWidth ? maxWidth : _fileCardWidth,
          child: FileEntryCard(item: item as FileItem, mine: mine),
        ),
      },
    );
  }
}

/// Pictures sent together (one batch from one device), as a grid of up to
/// nine; "+N" on the last one when there are more. A tap on a picture
/// opens it in the viewer, where the others are a swipe away. The grid's
/// "…" acts on all of them together (delete); one picture's own actions
/// (copy, save, open with) are in the viewer.
class PictureGroupEntry extends StatelessWidget {
  const PictureGroupEntry({
    super.key,
    required this.items,
    required this.showMeta,
  });

  final List<FileItem> items;
  final bool showMeta;

  @override
  Widget build(BuildContext context) {
    final first = items.first;
    final mine = AppScope.of(context).isSelf(first.id.author);
    return _EntryRow(
      item: first,
      mine: mine,
      showMeta: showMeta,
      more: _MoreButton(
        key: ValueKey('more-grid-${first.id.author}-${first.id.seq}'),
        actions: () => pictureGroupActions(context, items),
      ),
      bubble: (maxWidth) =>
          PictureGrid(items: items, maxWidth: maxWidth, mine: mine),
    );
  }
}

class _EntryRow extends StatelessWidget {
  const _EntryRow({
    required this.item,
    required this.mine,
    required this.showMeta,
    required this.more,
    required this.bubble,
  });

  final TimelineItem item;
  final bool mine;
  final bool showMeta;
  final Widget more;
  final Widget Function(double maxWidth) bubble;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: EdgeInsets.only(top: showMeta ? 14 : 4),
      child: LayoutBuilder(
        builder: (context, constraints) {
          final maxWidth = _bubbleMax(constraints.maxWidth);
          final body = ConstrainedBox(
            constraints: BoxConstraints(maxWidth: maxWidth),
            child: bubble(maxWidth),
          );
          return Column(
            crossAxisAlignment: mine
                ? CrossAxisAlignment.end
                : CrossAxisAlignment.start,
            children: [
              if (showMeta)
                Padding(
                  padding: EdgeInsets.only(
                    left: mine ? 0 : 4,
                    right: mine ? 4 : 0,
                    bottom: 5,
                  ),
                  child: _Meta(item: item, mine: mine),
                ),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: mine
                    ? [more, const SizedBox(width: 2), Flexible(child: body)]
                    : [Flexible(child: body), const SizedBox(width: 2), more],
              ),
            ],
          );
        },
      ),
    );
  }
}

/// Above the first bubble of a group: the device and the time for what
/// arrived; just the time for what this device sent.
class _Meta extends StatelessWidget {
  const _Meta({required this.item, required this.mine});

  final TimelineItem item;
  final bool mine;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final c = context.fb;
    final time = Text(
      formatClock(
        item.timestamp,
        Localizations.localeOf(context).toLanguageTag(),
      ),
      style: context.text.labelSmall!.copyWith(
        color: c.inkFaint,
        fontFeatures: const [FontFeature.tabularFigures()],
      ),
    );
    if (mine) return time;
    final device = app.deviceOf(item.id.author);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (device != null) ...[
          PlatformIcon(device.platform, size: 14, color: c.inkSoft),
          const SizedBox(width: 5),
        ],
        Flexible(
          child: Text(
            device?.name ?? l.removedDevice,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: context.text.labelMedium!.copyWith(color: c.inkSoft),
          ),
        ),
        const SizedBox(width: 8),
        time,
      ],
    );
  }
}

BoxDecoration _bubbleDecoration(BuildContext context, {required bool mine}) {
  final c = context.fb;
  return BoxDecoration(
    color: mine ? c.mine : c.paper,
    borderRadius: BorderRadius.circular(FbShape.entry),
  );
}

/// The "…" beside every bubble: copy, save, open with another app,
/// delete, as the entry allows ([entryActions]). Right-click and
/// long-press inside an entry are left to the text in it (select and
/// copy); this is the one way into the entry's actions.
class _MoreButton extends StatelessWidget {
  const _MoreButton({super.key, required this.actions});

  final List<MenuAction> Function() actions;

  @override
  Widget build(BuildContext context) {
    return IconButton(
      tooltip: L10n.of(context).moreActions,
      onPressed: () => showActionMenu(
        context,
        anchor: globalRectOf(context),
        actions: actions(),
      ),
      icon: const Icon(Icons.more_horiz_rounded, size: 18),
      color: context.fb.inkFaint,
      style: IconButton.styleFrom(
        minimumSize: const Size(32, 32),
        padding: EdgeInsets.zero,
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      ),
    );
  }
}

/// The text's own menu (Copy, Select all) only when part of it is
/// selected: a right-click or long-press elsewhere in the entry shows
/// nothing.
Widget _selectionMenu(BuildContext context, EditableTextState editable) {
  final selection = editable.textEditingValue.selection;
  if (!selection.isValid || selection.isCollapsed) {
    return const SizedBox.shrink();
  }
  return AdaptiveTextSelectionToolbar.editableText(editableTextState: editable);
}

class TextEntryCard extends StatelessWidget {
  const TextEntryCard({super.key, required this.item, required this.mine});

  final TextItem item;
  final bool mine;

  @override
  Widget build(BuildContext context) {
    final style = context.text.bodyLarge!.copyWith(fontSize: 15, height: 1.45);
    return Container(
      key: ValueKey('text-${item.id.author}-${item.id.seq}'),
      decoration: _bubbleDecoration(context, mine: mine),
      padding: const EdgeInsets.fromLTRB(13, 8, 13, 8),
      child: SelectableText(
        item.text,
        style: style,
        contextMenuBuilder: _selectionMenu,
      ),
    );
  }
}

/// A file as a card: its kind, name, and state (with the transfer's
/// progress and the answers it is waiting for). A tap opens a received
/// file.
class FileEntryCard extends StatelessWidget {
  const FileEntryCard({
    super.key,
    required this.item,
    required this.mine,
    this.tappable = true,
  });

  final FileItem item;
  final bool mine;

  /// False inside a picture bubble, which handles the tap itself.
  final bool tappable;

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

    final content = Padding(
      padding: const EdgeInsets.fromLTRB(12, 10, 14, 10),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 38,
            height: 38,
            decoration: BoxDecoration(
              color: mine ? c.paper.withValues(alpha: 0.55) : c.fog,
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
      ),
    );

    final decoration = _bubbleDecoration(
      context,
      mine: mine,
    ).copyWith(border: asking ? Border.all(color: c.relay, width: 1.2) : null);
    if (!tappable) {
      return DecoratedBox(decoration: decoration, child: content);
    }
    Widget card = Container(
      decoration: decoration,
      child: Material(
        type: MaterialType.transparency,
        child: InkWell(
          key: ValueKey('file-${item.id.author}-${item.id.seq}'),
          borderRadius: BorderRadius.circular(FbShape.entry),
          onTap: openable ? () => FileActions.open(context, item) : null,
          mouseCursor: fbClickCursor,
          child: content,
        ),
      ),
    );
    if (received && platform.canDragOut) {
      card = _DragOutSource(item: item, child: card);
    }
    return card;
  }
}

/// A received or sent picture shown as itself, at its own proportions
/// (within [_pictureMaxWidth] × [_pictureMaxHeight]), with rounded
/// corners and no name or size. A tap opens the viewer, which zooms the
/// picture out of this one ([pictureHeroTag]) and starts from the same
/// decoded image. A picture that turns out not to be readable becomes a
/// file card.
class PictureBubble extends StatelessWidget {
  const PictureBubble({
    super.key,
    required this.item,
    required this.mine,
    required this.maxWidth,
  });

  final FileItem item;
  final bool mine;
  final double maxWidth;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final path = viewablePath(item)!;
    final width = maxWidth < _pictureMaxWidth ? maxWidth : _pictureMaxWidth;
    final placeholder = Container(
      width: width,
      height: width * 0.75,
      color: mine ? c.mine : c.paper,
    );
    final fallback = SizedBox(
      width: maxWidth < _fileCardWidth ? maxWidth : _fileCardWidth,
      child: FileEntryCard(item: item, mine: mine, tappable: false),
    );
    return _PictureTap(
      item: item,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(FbShape.entry),
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxWidth: width,
            maxHeight: _pictureMaxHeight,
          ),
          child: Hero(
            tag: pictureHeroTag(item.id),
            child: SafeImage(
              key: const ValueKey('thumbnail'),
              path: path,
              image: thumbnailImage(
                path,
                MediaQuery.devicePixelRatioOf(context),
              ),
              semanticLabel: item.displayName,
              placeholder: placeholder,
              fallback: fallback,
              frameBuilder: (context, child, frame, synchronous) =>
                  frame == null && !synchronous ? placeholder : child,
            ),
          ),
        ),
      ),
    );
  }
}

/// Tap to open in the viewer; on a computer, drag a received picture out
/// of the window. On iPhone a long press lifts the picture with its menu
/// under it, as in Messages, WhatsApp and Telegram.
class _PictureTap extends StatelessWidget {
  const _PictureTap({required this.item, required this.child});

  final FileItem item;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    Widget tap = GestureDetector(
      key: ValueKey('file-${item.id.author}-${item.id.seq}'),
      behavior: HitTestBehavior.opaque,
      onTap: () => FileActions.open(context, item),
      child: MouseRegion(cursor: SystemMouseCursors.click, child: child),
    );
    if (receivedFile(item) != null && AppScope.platformOf(context).canDragOut) {
      tap = _DragOutSource(item: item, child: tap);
    }
    if (useCupertino(context)) {
      final shown = tap;
      tap = CupertinoContextMenu.builder(
        key: ValueKey('lift-${item.id.author}-${item.id.seq}'),
        enableHapticFeedback: true,
        actions: contextMenuActions(context, entryActions(context, item)),
        // In place: the picture as it is. Lifted: the whole picture (a grid
        // tile is a cropped square), from the thumbnail already decoded.
        // The lifted copy has no Hero: only the timeline's picture flies to
        // the viewer.
        builder: (context, animation) =>
            animation.value == 0 ? shown : _LiftedPicture(item: item),
      );
    }
    return tap;
  }
}

/// The picture lifted by a long press (iPhone): whole, rounded, at most
/// [_maxSize]; the thumbnail keeps the picture's proportions.
class _LiftedPicture extends StatelessWidget {
  const _LiftedPicture({required this.item});

  final FileItem item;

  static const _maxSize = Size(300, 420);

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final path = viewablePath(item)!;
    final blank = Container(
      width: _maxSize.width,
      height: _maxSize.width * 0.75,
      color: c.paper,
    );
    return ClipRRect(
      borderRadius: BorderRadius.circular(
        CupertinoContextMenu.kOpenBorderRadius,
      ),
      child: ConstrainedBox(
        constraints: BoxConstraints.loose(_maxSize),
        child: SafeImage(
          path: path,
          image: thumbnailImage(path, MediaQuery.devicePixelRatioOf(context)),
          semanticLabel: item.displayName,
          placeholder: blank,
          fallback: blank,
        ),
      ),
    );
  }
}

/// Up to nine pictures in a grid of two or three columns.
class PictureGrid extends StatelessWidget {
  const PictureGrid({
    super.key,
    required this.items,
    required this.maxWidth,
    required this.mine,
  });

  final List<FileItem> items;
  final double maxWidth;
  final bool mine;

  static const _gap = 3.0;
  static const _maxTiles = 9;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final shown = items.length > _maxTiles
        ? items.sublist(0, _maxTiles)
        : items;
    final hidden = items.length - shown.length;
    final columns = shown.length == 2 || shown.length == 4 ? 2 : 3;
    final available = maxWidth < 300 ? maxWidth : 300.0;
    // Whole pixels, so a row always holds exactly [columns] tiles.
    final tile = ((available - _gap * (columns - 1)) / columns).floorToDouble();
    final width = tile * columns + _gap * (columns - 1);
    final dpr = MediaQuery.devicePixelRatioOf(context);

    Widget tileFor(int index) {
      final item = shown[index];
      final path = viewablePath(item)!;
      final blank = Container(color: mine ? c.mine : c.paper);
      final more = hidden > 0 && index == shown.length - 1;
      return SizedBox(
        width: tile,
        height: tile,
        child: _PictureTap(
          item: item,
          child: Stack(
            fit: StackFit.expand,
            children: [
              Hero(
                tag: pictureHeroTag(item.id),
                child: SafeImage(
                  path: path,
                  image: thumbnailImage(path, dpr),
                  fit: BoxFit.cover,
                  semanticLabel: item.displayName,
                  placeholder: blank,
                  fallback: Container(
                    color: mine ? c.mine : c.paper,
                    alignment: Alignment.center,
                    child: Icon(
                      Icons.image_outlined,
                      color: c.inkFaint,
                      size: 22,
                    ),
                  ),
                ),
              ),
              if (more)
                Container(
                  color: Colors.black.withValues(alpha: 0.45),
                  alignment: Alignment.center,
                  child: Text(
                    '+$hidden',
                    style: context.text.titleLarge!.copyWith(
                      color: Colors.white,
                    ),
                  ),
                ),
            ],
          ),
        ),
      );
    }

    return ClipRRect(
      key: ValueKey('grid-${items.first.id.author}-${items.first.id.seq}'),
      borderRadius: BorderRadius.circular(FbShape.entry),
      child: SizedBox(
        width: width,
        child: Wrap(
          spacing: _gap,
          runSpacing: _gap,
          children: [for (var i = 0; i < shown.length; i++) tileFor(i)],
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
                onPressed: () => AppShell.openAdvancedSettings(context),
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
                onPressed: () => AppShell.openAdvancedSettings(context),
                child: Text(l.changeSetting),
              ),
            ]),
          ],
        );

      case FileState.done:
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Save and open with: in the entry's "…" menu.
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
