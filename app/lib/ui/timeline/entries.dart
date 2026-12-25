import 'package:cupertino_ui/cupertino_ui.dart' show CupertinoContextMenu;
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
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
import 'delivery.dart';
import 'entry_actions.dart';
import 'full_text_page.dart';
import 'links.dart';
import 'selection.dart';

/// Pictures shown on their own (no file card) are at most this large, so
/// a tall photo does not fill the screen.
const _pictureMaxWidth = 260.0;
const _pictureMaxHeight = 320.0;

/// Room kept beside a picture for its "…".
const _moreRoom = 40.0;

/// Width of the "who and when" column on a wide window.
const _metaColumn = 148.0;

/// A picture this device has the bytes for and may decode: shown as the
/// picture itself. Anything else (still on its way, failed, too large) is a
/// file card with its state.
bool showsAsPicture(TimelineItem item) =>
    item is FileItem &&
    isImageFile(item.name, item.mime) &&
    viewablePath(item) != null &&
    item.size <= maxDecodeBytes;

/// A picture of a batch that is not on this device, and whose place in the
/// batch's grid is held by an empty tile instead of a file card: on its
/// way by itself (queued, arriving), one tap away (not downloaded), or
/// gone for good. A picture that waits for the user's answer or failed
/// stays a card, where the question and its buttons are.
bool holdsGridPlace(FileItem item) =>
    isImageFile(item.name, item.mime) &&
    item.size <= maxDecodeBytes &&
    switch (item.state) {
      FileState.queued ||
      FileState.transferring ||
      FileState.remote ||
      FileState.sourceUnavailable => true,
      _ => false,
    };

/// Belongs in its batch's grid: a picture that can be shown, or the place
/// of one that cannot yet ([holdsGridPlace]).
bool inPictureGrid(TimelineItem item) =>
    item is FileItem &&
    item.batchId != null &&
    (showsAsPicture(item) || holdsGridPlace(item));

/// One message of a conversation with its "who and when" line, and under
/// a message sent from here how far it got ([DeliveryLine]).
///
/// All the devices are the user's own, so messages are not split into left
/// and right: every message uses the full width, which long text needs.
/// What differs is the surface: what *arrived* sits on paper, what this
/// device sent is outlined. Messages from one device a few minutes apart
/// are grouped: only the first shows the device and time ([showMeta]). On a
/// wide window that line is a column on the left; on a phone it is above
/// the message.
class TimelineEntry extends StatelessWidget {
  const TimelineEntry({super.key, required this.item, required this.showMeta});

  final TimelineItem item;

  /// False for an entry that directly follows one from the same device.
  final bool showMeta;

  @override
  Widget build(BuildContext context) {
    final mine = item.isMine || AppScope.of(context).isSelf(item.id.author);
    final more = _MoreButton(
      key: ValueKey('more-${item.id.author}-${item.id.seq}'),
      items: [item],
      actions: () => entryActions(context, item),
    );
    return _EntryRow(
      items: [item],
      mine: mine,
      showMeta: showMeta,
      status: mine ? DeliveryLine(items: [item]) : null,
      body: switch (item) {
        TextItem() => TextEntryCard(
          item: item as TextItem,
          mine: mine,
          more: more,
        ),
        final FileItem file when showsAsPicture(file) => _PictureRow(
          more: more,
          picture: (maxWidth) =>
              SinglePicture(item: file, mine: mine, maxWidth: maxWidth),
        ),
        FileItem() => FileEntryCard(
          item: item as FileItem,
          mine: mine,
          more: more,
        ),
      },
    );
  }
}

/// Pictures sent together (one batch from one device), as a grid of up to
/// nine; "+N" on the last one when there are more. A tap on a picture
/// opens it in the viewer, where the others are a swipe away. The grid's
/// "…" acts on all of them together (select, forward, delete); one picture's
/// own actions (copy, save, open with) are in the viewer.
///
/// The grid has its full size from the moment the batch is announced:
/// pictures that are not here yet are empty tiles ([holdsGridPlace]), and
/// one line under the grid says how far the batch is ([_GridStatus]). So
/// a hundred photos on their way take the room of nine, not a hundred
/// file cards.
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
    final mine = first.isMine || AppScope.of(context).isSelf(first.id.author);
    return _EntryRow(
      items: items,
      mine: mine,
      showMeta: showMeta,
      status: mine ? DeliveryLine(items: items) : null,
      body: _PictureRow(
        more: _MoreButton(
          key: ValueKey('more-grid-${first.id.author}-${first.id.seq}'),
          items: items,
          actions: () => pictureGroupActions(context, items),
        ),
        picture: (maxWidth) => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            PictureGrid(items: items, maxWidth: maxWidth),
            ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth: PictureGrid.widthWithin(maxWidth),
              ),
              child: _GridStatus(items: items),
            ),
          ],
        ),
      ),
    );
  }
}

/// Under a grid with pictures that are not here: how many have arrived
/// (with "Cancel" for the rest), how many are not downloaded (with
/// "Download"), how many can no longer be had. Each button acts on all the
/// pictures its line counts. Nothing when every picture is here.
class _GridStatus extends StatelessWidget {
  const _GridStatus({required this.items});

  final List<FileItem> items;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final small = context.text.bodySmall!;
    final moving = [
      for (final item in items)
        if (item.state == FileState.queued ||
            item.state == FileState.transferring)
          item,
    ];
    final remote = [
      for (final item in items)
        if (item.state == FileState.remote) item,
    ];
    final gone = items
        .where((item) => item.state == FileState.sourceUnavailable)
        .length;
    if (moving.isEmpty && remote.isEmpty && gone == 0) {
      return const SizedBox.shrink();
    }
    final first = items.first;

    Widget row(Widget text, [Widget? action]) => Padding(
      padding: const EdgeInsets.only(top: 6, left: 2),
      child: Row(
        children: [
          Expanded(child: text),
          if (action != null) ...[const SizedBox(width: 8), action],
        ],
      ),
    );
    Text line(String text) =>
        Text(text, style: small.copyWith(color: c.inkSoft));

    final rows = <Widget>[];
    if (moving.isNotEmpty) {
      final arriving = moving
          .where((item) => item.state == FileState.transferring)
          .toList();
      // Bytes of the pictures that were to come by themselves: those here
      // and those on their way.
      final here = items.where(
        (item) => item.state == FileState.done && !item.isMine,
      );
      final total = [...here, ...moving].fold(0, (sum, f) => sum + f.size);
      final got =
          here.fold(0, (sum, f) => sum + f.size) +
          moving.fold(0, (sum, f) => sum + f.received);
      final author =
          app.deviceOf(first.id.author)?.name ??
          (first.authorName.isEmpty ? l.removedDevice : first.authorName);
      rows
        ..add(
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: _Bar(
              progress: total == 0 ? 0 : (got / total).clamp(0, 1),
              color: arriving.isEmpty
                  ? c.offline
                  : c.route(arriving.first.via ?? PeerConnection.direct),
            ),
          ),
        )
        ..add(
          row(
            // Nothing arriving: every source is away.
            line(
              arriving.isEmpty
                  ? l.fileWaitingFor(author)
                  : l.picturesReceived(
                      items.where(showsAsPicture).length,
                      items.length,
                    ),
            ),
            TextButton(
              key: ValueKey('grid-cancel-${first.id.author}-${first.id.seq}'),
              style: _compactButton(null),
              onPressed: () {
                for (final item in moving) {
                  app.cancel(item.id);
                }
              },
              child: Text(l.cancel),
            ),
          ),
        );
    }
    if (remote.isNotEmpty) {
      rows.add(
        row(
          line(l.picturesNotDownloaded(remote.length)),
          OutlinedButton.icon(
            key: ValueKey('grid-download-${first.id.author}-${first.id.seq}'),
            style: _compactButton(null),
            onPressed: () {
              for (final item in remote) {
                app.download(item.id);
              }
            },
            icon: const Icon(Icons.arrow_downward_rounded, size: 16),
            label: Text(l.download),
          ),
        ),
      );
    }
    if (gone > 0) rows.add(row(line(l.picturesGone(gone))));
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: rows,
    );
  }
}

/// The small buttons under a file's or a grid's state line.
ButtonStyle _compactButton(ButtonStyle? base) =>
    (base ?? const ButtonStyle()).copyWith(
      minimumSize: const WidgetStatePropertyAll(Size(0, 34)),
      padding: const WidgetStatePropertyAll(
        EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      ),
    );

/// One row of the timeline: a message, or a grid of pictures ([items]).
///
/// While messages are being selected ([SelectionScope]) the row is a check
/// box: a tap anywhere on it picks it or takes it out, and nothing in it
/// reacts. The layer that does this lies over the row, so the row itself
/// stays as it was.
class _EntryRow extends StatelessWidget {
  const _EntryRow({
    required this.items,
    required this.mine,
    required this.showMeta,
    required this.body,
    this.status,
  });

  final List<TimelineItem> items;
  final bool mine;
  final bool showMeta;
  final Widget body;

  /// Under the body: how far a message sent from here got.
  final Widget? status;

  /// How far the layer over a row being selected reaches past it.
  static const _reach = 3.0;

  @override
  Widget build(BuildContext context) {
    final selection = SelectionScope.maybeOf(context);
    final selecting = selection?.active ?? false;
    final wide = context.isWide;
    final item = items.first;
    final gap = showMeta ? (wide ? 14.0 : 16.0) : 6.0;
    // The keyboard and screen readers stay out of the row while selecting,
    // as the pointer does.
    final body = ExcludeFocus(
      excluding: selecting,
      child: ExcludeSemantics(
        excluding: selecting,
        child: status == null
            ? this.body
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [this.body, status!],
              ),
      ),
    );
    final row = wide
        ? Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: _metaColumn,
                child: showMeta
                    ? Padding(
                        padding: const EdgeInsets.only(top: 10, right: 16),
                        child: _Meta(item: item, mine: mine, stacked: true),
                      )
                    : null,
              ),
              Expanded(child: body),
            ],
          )
        : Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (showMeta)
                Padding(
                  padding: const EdgeInsets.only(left: 2, bottom: 6),
                  child: _Meta(item: item, mine: mine, stacked: false),
                ),
              body,
            ],
          );
    return Stack(
      clipBehavior: Clip.none,
      fit: StackFit.passthrough,
      children: [
        Padding(
          padding: EdgeInsets.only(top: gap),
          child: row,
        ),
        if (selection != null && selecting)
          Positioned(
            left: -2 * _reach,
            right: -2 * _reach,
            top: gap - _reach,
            bottom: -_reach,
            child: _SelectLayer(selection: selection, items: items),
          ),
      ],
    );
  }
}

/// Over a row while messages are being selected: takes every tap, tints the
/// row when it is picked, and is what a screen reader finds.
class _SelectLayer extends StatelessWidget {
  const _SelectLayer({required this.selection, required this.items});

  final MessageSelection selection;
  final List<TimelineItem> items;

  @override
  Widget build(BuildContext context) {
    final selected = selection.contains(items);
    final shape = BorderRadius.circular(FbShape.entry);
    return MergeSemantics(
      child: Semantics(
        checked: selected,
        label: switch (items) {
          [TextItem(:final text)] => text,
          [final FileItem file] => file.displayName,
          _ => L10n.of(context).transferCount(items.length),
        },
        child: Material(
          color: selected
              ? context.fb.ink.withValues(alpha: 0.08)
              : Colors.transparent,
          borderRadius: shape,
          child: InkWell(
            borderRadius: shape,
            mouseCursor: fbClickCursor,
            onTap: () => selection.toggle(items),
          ),
        ),
      ),
    );
  }
}

/// A picture or a grid at the start of the row and its "…" at the end,
/// where the cards have theirs.
class _PictureRow extends StatelessWidget {
  const _PictureRow({required this.picture, required this.more});

  final Widget Function(double maxWidth) picture;
  final Widget more;

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) {
        final room = constraints.maxWidth - _moreRoom;
        return Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Align(
                alignment: AlignmentDirectional.topStart,
                child: picture(room > 0 ? room : 0),
              ),
            ),
            Padding(padding: const EdgeInsets.only(right: 4), child: more),
          ],
        );
      },
    );
  }
}

/// Who sent it and when: the device's icon and name ("This device" for
/// what was sent from here) and the time; [stacked] puts the time under
/// the name (the wide window's left column).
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
    final name = mine
        ? l.thisDevice
        : (device?.name ??
              (item.authorName.isEmpty ? l.removedDevice : item.authorName));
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
      formatClock(
        item.timestamp,
        Localizations.localeOf(context).toLanguageTag(),
      ),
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

/// Arrived: on paper. Sent from this device: outlined.
BoxDecoration _cardDecoration(BuildContext context, {required bool mine}) {
  final c = context.fb;
  return BoxDecoration(
    color: mine ? Colors.transparent : c.paper,
    borderRadius: BorderRadius.circular(FbShape.entry),
    border: Border.all(color: mine ? c.line : c.paper),
  );
}

/// The "…" at the end of every entry: copy, save, open with another app,
/// select, delete, as the entry allows ([entryActions]). Right-click and
/// long-press inside an entry are left to the text in it (select and
/// copy); this is the one way into the entry's actions, and into selecting
/// several messages. While messages are being selected its place shows
/// whether this one is picked.
class _MoreButton extends StatelessWidget {
  const _MoreButton({super.key, required this.items, required this.actions});

  /// The message, or the pictures of the grid.
  final List<TimelineItem> items;
  final List<MenuAction> Function() actions;

  @override
  Widget build(BuildContext context) {
    final selection = SelectionScope.maybeOf(context);
    final selecting = selection?.active ?? false;
    final picked = selecting && selection!.contains(items);
    final first = items.first.id;
    final grid = items.length > 1 ? 'grid-' : '';
    return IconButton(
      tooltip: L10n.of(context).moreActions,
      onPressed: () => showActionMenu(
        context,
        anchor: globalRectOf(context),
        actions: actions(),
      ),
      // The same button either way, so the row keeps its layout; while
      // selecting, the layer over the row takes the taps.
      icon: selecting
          ? Icon(
              picked
                  ? Icons.check_circle_rounded
                  : Icons.radio_button_unchecked_rounded,
              key: ValueKey('check-$grid${first.author}-${first.seq}'),
              size: 20,
            )
          : const Icon(Icons.more_horiz_rounded, size: 18),
      color: picked ? context.fb.ink : context.fb.inkFaint,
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

/// Text across the whole row, with its "…" on the right. Web addresses in
/// it open on a tap ([LinkedText]).
///
/// A long text is folded so it does not push everything else off the
/// screen: past [foldAbove] lines only the first [foldedLines] show, with
/// "Show all" under them; that (or a tap on the text) opens the whole text
/// on its own page ([FullTextPage]).
class TextEntryCard extends StatelessWidget {
  const TextEntryCard({
    super.key,
    required this.item,
    required this.mine,
    this.more,
  });

  final TextItem item;
  final bool mine;
  final Widget? more;

  static const foldAbove = 12;
  static const foldedLines = 8;

  @override
  Widget build(BuildContext context) {
    final style = context.text.bodyLarge!.copyWith(fontSize: 15, height: 1.5);
    return Container(
      key: ValueKey('text-${item.id.author}-${item.id.seq}'),
      width: double.infinity,
      decoration: _cardDecoration(context, mine: mine),
      padding: EdgeInsets.fromLTRB(14, 6, more == null ? 14 : 4, 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Padding(
              padding: const EdgeInsets.symmetric(vertical: 6),
              child: LayoutBuilder(
                builder: (context, constraints) =>
                    _isLong(context, style, constraints.maxWidth)
                    ? _folded(context, style)
                    : LinkedText(
                        item.text,
                        style: style,
                        contextMenuBuilder: _selectionMenu,
                      ),
              ),
            ),
          ),
          if (more != null) ...[const SizedBox(width: 4), more!],
        ],
      ),
    );
  }

  bool _isLong(BuildContext context, TextStyle style, double width) {
    final painter = TextPainter(
      text: TextSpan(text: item.text, style: style),
      textDirection: Directionality.of(context),
      textScaler: MediaQuery.textScalerOf(context),
      maxLines: foldAbove,
    )..layout(maxWidth: width);
    final long = painter.didExceedMaxLines;
    painter.dispose();
    return long;
  }

  Widget _folded(BuildContext context, TextStyle style) {
    final key = '${item.id.author}-${item.id.seq}';
    void open() => FullTextPage.open(context, item);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        GestureDetector(
          onTap: open,
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: Text(
              item.text,
              key: ValueKey('folded-$key'),
              style: style,
              maxLines: foldedLines,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ),
        const SizedBox(height: 2),
        TextButton(
          key: ValueKey('show-all-$key'),
          onPressed: open,
          style: TextButton.styleFrom(
            padding: const EdgeInsets.symmetric(vertical: 4),
            minimumSize: const Size(0, 32),
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
          ),
          child: Text(L10n.of(context).showAll),
        ),
      ],
    );
  }
}

/// A file as a card across the row: its kind, name, and state (with the
/// transfer's progress and the answers it is waiting for), and its "…" on
/// the right. A tap opens a received file.
class FileEntryCard extends StatelessWidget {
  const FileEntryCard({
    super.key,
    required this.item,
    required this.mine,
    this.more,
    this.tappable = true,
  });

  final FileItem item;
  final bool mine;
  final Widget? more;

  /// False inside [SinglePicture] (its fallback), which handles the tap.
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
    final kept = FileActions.kept(context, item) != null;
    // Pictures open in FerryBeam's viewer, other files in the system's
    // viewer; received ones and ones sent from here alike.
    final openable = (image && path != null) || openableFile(item) != null;

    final content = Padding(
      padding: EdgeInsets.fromLTRB(12, 10, more == null ? 14 : 4, 10),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 38,
            height: 38,
            decoration: BoxDecoration(
              color: c.fog,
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
                _SendProgress(item: item),
              ],
            ),
          ),
          if (more != null) ...[const SizedBox(width: 4), more!],
        ],
      ),
    );

    final decoration = _cardDecoration(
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
    if (kept && platform.canDragOut) {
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
class SinglePicture extends StatelessWidget {
  const SinglePicture({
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
      color: c.fog,
    );
    final fallback = FileEntryCard(item: item, mine: mine, tappable: false);
    return _PictureTap(
      item: item,
      child: ClipRRect(
        borderRadius: BorderRadius.circular(FbShape.entry),
        child: ConstrainedBox(
          constraints: BoxConstraints(
            maxWidth: width,
            maxHeight: _pictureMaxHeight,
          ),
          child: Stack(
            children: [
              Hero(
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
              _PictureSendBar(item: item),
            ],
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
  const _PictureTap({required this.item, this.grid, required this.child});

  final FileItem item;

  /// The pictures of the grid this one is in.
  final List<FileItem>? grid;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    Widget tap = GestureDetector(
      key: ValueKey('file-${item.id.author}-${item.id.seq}'),
      behavior: HitTestBehavior.opaque,
      onTap: () => FileActions.open(context, item),
      child: MouseRegion(cursor: SystemMouseCursors.click, child: child),
    );
    if (FileActions.kept(context, item) != null &&
        AppScope.platformOf(context).canDragOut) {
      tap = _DragOutSource(item: item, child: tap);
    }
    if (useCupertino(context)) {
      final shown = tap;
      tap = CupertinoContextMenu.builder(
        key: ValueKey('lift-${item.id.author}-${item.id.seq}'),
        enableHapticFeedback: true,
        actions: contextMenuActions(
          context,
          entryActions(context, item, grid: grid),
        ),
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

/// Up to nine pictures in a grid of two or three columns. A picture that
/// is not on this device ([holdsGridPlace]) is an empty tile in its place.
class PictureGrid extends StatelessWidget {
  const PictureGrid({super.key, required this.items, required this.maxWidth});

  final List<FileItem> items;
  final double maxWidth;

  static const _gap = 3.0;
  static const _maxTiles = 9;
  static const _maxWidth = 300.0;

  /// How wide a grid is at most where [maxWidth] is available.
  static double widthWithin(double maxWidth) =>
      maxWidth < _maxWidth ? maxWidth : _maxWidth;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final shown = items.length > _maxTiles
        ? items.sublist(0, _maxTiles)
        : items;
    final hidden = items.length - shown.length;
    final columns = shown.length == 2 || shown.length == 4 ? 2 : 3;
    final available = widthWithin(maxWidth);
    // Whole pixels, so a row always holds exactly [columns] tiles.
    final tile = ((available - _gap * (columns - 1)) / columns).floorToDouble();
    final width = tile * columns + _gap * (columns - 1);
    final dpr = MediaQuery.devicePixelRatioOf(context);

    Widget tileFor(int index) {
      final item = shown[index];
      final more = hidden > 0 && index == shown.length - 1;
      final count = Container(
        color: Colors.black.withValues(alpha: 0.45),
        alignment: Alignment.center,
        child: Text(
          '+$hidden',
          style: context.text.titleLarge!.copyWith(color: Colors.white),
        ),
      );
      if (!showsAsPicture(item)) {
        return SizedBox(
          width: tile,
          height: tile,
          child: Stack(
            fit: StackFit.expand,
            children: [
              _EmptyTile(item: item, plain: more),
              if (more) IgnorePointer(child: count),
            ],
          ),
        );
      }
      final path = viewablePath(item)!;
      final blank = Container(color: c.fog);
      return SizedBox(
        width: tile,
        height: tile,
        child: _PictureTap(
          item: item,
          grid: items,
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
                    color: c.fog,
                    alignment: Alignment.center,
                    child: Icon(
                      Icons.image_outlined,
                      color: c.inkFaint,
                      size: 22,
                    ),
                  ),
                ),
              ),
              _PictureSendBar(item: item),
              if (more) count,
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

/// The place in a grid of a picture that is not on this device: a thin
/// bar while its bytes arrive, an arrow when it is not downloaded (a tap
/// downloads this one), a crossed-out picture when it can no longer be
/// had. On paper, like what arrived, so that it stands out from the page.
class _EmptyTile extends StatelessWidget {
  const _EmptyTile({required this.item, this.plain = false});

  final FileItem item;

  /// No icon: the tile carries the grid's "+N".
  final bool plain;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final key = ValueKey('file-${item.id.author}-${item.id.seq}');
    final remote = item.state == FileState.remote;
    final tile = Stack(
      fit: StackFit.expand,
      children: [
        ColoredBox(
          color: c.paper,
          child: plain
              ? null
              : Icon(
                  switch (item.state) {
                    FileState.remote => Icons.arrow_downward_rounded,
                    FileState.sourceUnavailable => Icons.hide_image_outlined,
                    _ => Icons.image_outlined,
                  },
                  color: remote ? c.inkSoft : c.inkFaint,
                  size: 22,
                ),
        ),
        if (item.state == FileState.transferring && !plain)
          Positioned(
            left: 6,
            right: 6,
            bottom: 6,
            child: _Bar(
              progress: item.progress,
              color: c.route(item.via ?? PeerConnection.direct),
            ),
          ),
      ],
    );
    if (!remote) {
      return Semantics(key: key, label: item.displayName, child: tile);
    }
    return Semantics(
      button: true,
      label: '${L10n.of(context).download}: ${item.displayName}',
      child: GestureDetector(
        key: key,
        behavior: HitTestBehavior.opaque,
        onTap: () => AppScope.read(context).download(item.id),
        child: MouseRegion(cursor: SystemMouseCursors.click, child: tile),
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
    // Only web browsers can serve it: no faster connection will come.
    final web = _onlyFromWeb(app, item);
    final authorName =
        author?.name ??
        (item.authorName.isEmpty ? l.removedDevice : item.authorName);

    Widget line(String text, {Color? color}) =>
        Text(text, style: small.copyWith(color: color ?? c.inkSoft));

    Widget actions(List<Widget> children) => Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Wrap(spacing: 8, runSpacing: 6, children: children),
    );

    const compact = _compactButton;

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
            _Bar(
              progress: item.progress,
              color: c.offline,
              indeterminate: false,
            ),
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
                  child: _Bar(progress: item.progress, color: c.route(via)),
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
                if (remaining != null && !via.isSlow)
                  Text(remaining, style: small),
              ],
            ),
            // On the slow line: say so, how long, and what would help.
            if (via.isSlow) ...[
              const SizedBox(height: 4),
              line(
                item.bytesPerSecond > 0
                    ? (web ? l.fileSlowEtaWeb : l.fileSlowEta)(
                        formatEta(
                          l,
                          item.size - item.received,
                          item.bytesPerSecond,
                        ),
                      )
                    : (web ? l.fileSlowLongWeb : l.fileSlowLong),
              ),
            ],
          ],
        );

      case FileState.awaitingRelayConfirm:
        final via = _slowLine(item);
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (item.received > 0) ...[
              const SizedBox(height: 4),
              _Bar(progress: item.progress, color: c.route(via), paused: true),
              const SizedBox(height: 4),
            ],
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Padding(
                  padding: const EdgeInsets.only(top: 3),
                  child: RouteGlyph(via, width: 24),
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(
                    (web ? l.fileSlowQuestionWeb : l.fileSlowQuestion)(
                      formatEta(
                        l,
                        item.size - item.received,
                        app.lastSlowRate[via] ?? 0,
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
                    backgroundColor: c.route(via),
                    foregroundColor: c.paper,
                  ),
                ),
                onPressed: () => app.confirmRelay(item.id, allow: true),
                child: Text(l.useRelay),
              ),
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

      case FileState.awaitingDirect:
        final via = _slowLine(item);
        final never = app.connection?.slowFiles.never ?? false;
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const SizedBox(height: 4),
            _Bar(progress: item.progress, color: c.route(via), paused: true),
            const SizedBox(height: 6),
            Row(
              children: [
                RouteGlyph(via, width: 24),
                const SizedBox(width: 6),
                Expanded(child: line(_waitingText(l, app, item, web: web))),
              ],
            ),
            actions([
              // Held for another reason than the setting on Bluetooth (it
              // has no cap) or from a web browser (nothing faster will
              // come) below the cap: the user may start the file anyway.
              if (!never &&
                  (via == PeerConnection.bluetooth ||
                      (web && !_overRelayCap(app, item))))
                TextButton(
                  style: compact(null),
                  onPressed: () => app.confirmRelay(item.id, allow: true),
                  child: Text(l.useRelay),
                ),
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
            Expanded(
              child: line(
                // The sender and every other device that had it are no
                // longer the user's devices: it can never be fetched.
                item.error == 'not_member'
                    ? l.fileSourcesLeft(authorName)
                    : l.fileSourceGone(authorName),
              ),
            ),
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

/// The sender's side: another device downloading this file from this
/// one, as a bar per device. How far the file got to each device once it
/// is done is the [DeliveryLine] under the card.
class _SendProgress extends StatelessWidget {
  const _SendProgress({required this.item});

  final FileItem item;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final small = context.text.bodySmall!;
    final sending = app.uploadsOf(item.id);
    if (sending.isEmpty) return const SizedBox.shrink();
    String name(String peer) => app.nameOf(peer) ?? l.removedDevice;

    return Column(
      key: ValueKey('send-progress-${item.id.author}-${item.id.seq}'),
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final u in sending) ...[
          const SizedBox(height: 8),
          _Bar(
            progress: u.total == 0 ? 1 : (u.bytesSent / u.total).clamp(0, 1),
            color: c.route(u.via),
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 12,
            runSpacing: 2,
            children: [
              Text(
                l.fileSendingTo(name(u.peer)),
                style: small.copyWith(color: c.ink),
              ),
              Text(
                formatProgressBytes(u.bytesSent, u.total),
                style: small.copyWith(
                  color: c.inkSoft,
                  fontFeatures: const [FontFeature.tabularFigures()],
                ),
              ),
            ],
          ),
        ],
      ],
    );
  }
}

/// A thin bar along the bottom of a picture while another device downloads
/// it from this one (the furthest-behind download when there are several).
class _PictureSendBar extends StatelessWidget {
  const _PictureSendBar({required this.item});

  final FileItem item;

  @override
  Widget build(BuildContext context) {
    final sending = AppScope.of(context).uploadsOf(item.id);
    if (sending.isEmpty) return const SizedBox.shrink();
    final slowest = sending.reduce(
      (a, b) => a.bytesSent * b.total <= b.bytesSent * a.total ? a : b,
    );
    return Positioned(
      key: ValueKey('picture-send-${item.id.author}-${item.id.seq}'),
      left: 6,
      right: 6,
      bottom: 6,
      child: _Bar(
        progress: slowest.total == 0
            ? 1
            : (slowest.bytesSent / slowest.total).clamp(0, 1),
        color: context.fb.route(slowest.via),
      ),
    );
  }
}

/// Why a file waits for a faster line, in the user's terms: their own
/// "never over the slow line" setting, the automatic size limit for the
/// slow line, or a plain wait (their own one-off answer, or the sender's
/// setting). From a web browser ([web]) no faster line ever comes, so the
/// texts say what will happen instead of promising one.
String _waitingText(
  L10n l,
  AppController app,
  FileItem item, {
  required bool web,
}) {
  if (app.connection?.slowFiles.never ?? false) {
    return web ? l.fileDirectOnlyWeb : l.fileWaitingFasterSetting;
  }
  // A shared relay takes files up to its cap only, whatever the user says.
  if (_overRelayCap(app, item)) {
    return web ? l.fileTooLargeWeb : l.fileTooLargeForSlowLine;
  }
  return web ? l.fileWaitingWeb : l.fileWaitingFaster;
}

/// The file waits on the relay and is larger than the shared relay's cap.
bool _overRelayCap(AppController app, FileItem item) {
  final cap = app.relayCapBytes;
  return _slowLine(item) == PeerConnection.relay &&
      cap != null &&
      item.size > cap;
}

/// Every device that could serve [item] (its sender and the other devices
/// it went to, as far as they are still the user's) is a web browser. A
/// browser is reached only through the server, so a faster connection never
/// comes; while another kind of device could serve the file, it may.
bool _onlyFromWeb(AppController app, FileItem item) {
  final sources = {
    item.id.author,
    for (final r in item.otherRecipients) r.device,
  }..removeWhere(app.isSelf);
  final platforms = [for (final id in sources) app.deviceOf(id)?.platform]
      .nonNulls;
  return platforms.isNotEmpty &&
      platforms.every((p) => p == DevicePlatform.web);
}

/// The slow line a held file is on (the relay unless it says Bluetooth).
PeerConnection _slowLine(FileItem item) => item.via == PeerConnection.bluetooth
    ? PeerConnection.bluetooth
    : PeerConnection.relay;

/// Progress bar whose colour is the path the bytes are on.
class _Bar extends StatelessWidget {
  const _Bar({
    required this.progress,
    required this.color,
    this.paused = false,
    this.indeterminate = false,
  });

  final double progress;
  final Color color;
  final bool paused;
  final bool indeterminate;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Semantics(
      label: '${(progress * 100).round()}%',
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
                widthFactor: progress,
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
