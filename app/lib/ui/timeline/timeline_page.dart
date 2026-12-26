import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/photo_log.dart';
import '../../platform/platform_services.dart'
    show PlatformServices, UpdateMode;
import '../../theme/theme.dart';
import '../devices/device_detail.dart';
import '../files/file_kind.dart' show fileNameOf, isImageFile;
import '../files/image_viewer.dart' show StagedPictureViewer;
import '../files/safe_image.dart' show SafeImage;
import '../format.dart';
import '../scope.dart';
import '../shell.dart';
import '../update_notes.dart';
import '../../state/app_controller.dart';
import '../widgets/action_menu.dart';
import '../widgets/adaptive.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';
import 'entries.dart';
import 'entry_actions.dart';
import 'selection.dart';

/// One conversation: the messages with one device, the ones to "All
/// devices", or (with one other device or none) everything on this device.
/// It shows the controller's [AppController.shownScope].
///
/// It keeps which messages are being selected ([MessageSelection]); a bar
/// then takes the send box's place until deleting or forwarding them is
/// confirmed. The system's back or Escape ends that first.
class ConversationPage extends StatefulWidget {
  const ConversationPage({
    super.key,
    required this.scope,
    required this.onAddDevice,
    this.showBack = false,
    this.showBanners = true,
    this.active = true,
  });

  final Scope scope;

  /// Opens the "add a device" flow on the Devices page.
  final VoidCallback onAddDevice;

  /// A back arrow to the conversation list (phones).
  final bool showBack;

  /// The notices about this device and its connection go above the
  /// messages (the list shows them instead on a phone).
  final bool showBanners;

  /// This is the page on screen (the system's back concerns it only then).
  final bool active;

  @override
  State<ConversationPage> createState() => _ConversationPageState();
}

class _ConversationPageState extends State<ConversationPage> {
  final _selection = MessageSelection();
  bool _selecting = false;

  /// Has the keyboard while messages are being selected (Escape); taking it
  /// from the text field also closes a phone's keyboard.
  final _keys = FocusNode(skipTraversal: true);

  @override
  void initState() {
    super.initState();
    _selection.addListener(_onSelection);
  }

  @override
  void didUpdateWidget(ConversationPage old) {
    super.didUpdateWidget(old);
    if (old.scope != widget.scope) _selection.end();
  }

  @override
  void dispose() {
    _selection.dispose();
    _keys.dispose();
    super.dispose();
  }

  void _onSelection() {
    if (_selecting == _selection.active) return;
    setState(() => _selecting = _selection.active);
    if (_selecting) _keys.requestFocus();
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (!_selecting ||
        event is! KeyDownEvent ||
        event.logicalKey != LogicalKeyboardKey.escape) {
      return KeyEventResult.ignored;
    }
    _selection.end();
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final scope = widget.scope;
    return SelectionScope(
      selection: _selection,
      child: PopScope(
        canPop: !(_selecting && widget.active),
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _selection.end();
        },
        child: Focus(
          focusNode: _keys,
          onKeyEvent: _onKey,
          child: Column(
            children: [
              ConversationHeader(scope: scope, showBack: widget.showBack),
              if (widget.showBanners)
                HomeBanners(onAddDevice: widget.onAddDevice),
              Expanded(
                child: _TimelineList(
                  key: ValueKey(('conversation', scope)),
                  scope: scope,
                  onAddDevice: widget.onAddDevice,
                ),
              ),
              if (_selecting) const _SelectionBar(),
              // Kept, with what is typed and staged in it, while the
              // selection bar is in its place.
              Offstage(
                offstage: _selecting,
                child: ExcludeFocus(
                  excluding: _selecting,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      const _PreparingBar(),
                      Composer(
                        key: ValueKey(('composer', scope)),
                        scope: scope,
                        bannersShown: widget.showBanners,
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The notices about this device's link to the others, the server and the
/// space used, one under the other (each only while it applies).
class HomeBanners extends StatelessWidget {
  const HomeBanners({super.key, required this.onAddDevice});

  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      _CircleBanner(onAddDevice: onAddDevice),
      const _RelayDownBanner(),
      const _StorageBanner(),
      const _UpdateBanner(),
    ],
  );
}

/// Shown over the window while files are dragged over it: what a drop does
/// ([title]: "Drop to add files" or "Drop to send") and where they go.
class DropOverlay extends StatelessWidget {
  const DropOverlay({super.key, required this.title, required this.hint});

  final String title;
  final String hint;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return IgnorePointer(
      child: Container(
        color: c.fog.withValues(alpha: 0.9),
        padding: const EdgeInsets.all(20),
        child: DecoratedBox(
          decoration: BoxDecoration(
            border: Border.all(color: c.ink, width: 1.5),
            borderRadius: BorderRadius.circular(FbShape.sheet),
          ),
          child: Center(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Icon(Icons.file_upload_outlined, size: 32, color: c.ink),
                const SizedBox(height: 10),
                Text(title, style: context.text.titleMedium),
                const SizedBox(height: 4),
                Text(hint, style: context.text.bodySmall),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The conversation's name and one short line about it, like a chat app's
/// header: the device and whether it can be reached ("Connected", "Not
/// connected"); for "All devices" (and the one conversation of a phone with
/// a single other device) how many are online. A tap opens the device's
/// page, or the devices page. Problems are told by the notices under it.
class ConversationHeader extends StatelessWidget {
  const ConversationHeader({
    super.key,
    required this.scope,
    this.showBack = false,
  });

  final Scope scope;
  final bool showBack;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final wide = context.isWide;
    final others = app.others;

    // Which device the conversation is with, if one: the device of the
    // conversation, or the only other device.
    final String? deviceId =
        scope.deviceId ??
        (scope.isEverything && others.length == 1
            ? others.single.device.id
            : null);
    final member = deviceId == null ? null : app.circle?.member(deviceId);

    final String title;
    final String status;
    Color? dot;
    PeerConnection? route;
    if (deviceId != null) {
      title = member?.device.name ?? app.nameOf(deviceId) ?? l.removedDevice;
      if (member == null) {
        status = l.headerRemoved;
        dot = null;
      } else {
        status = routeLabel(l, member.connection);
        // One device: how it is connected, drawn (direct, relay,
        // Bluetooth, offline), as on the device page.
        route = member.connection;
      }
    } else {
      title = scope.isAllDevices ? l.allDevices : l.navMessages;
      final online = others
          .where((m) => m.connection != PeerConnection.offline)
          .length;
      status = others.isEmpty
          ? l.timelineNoDevices
          : online == 0
          ? l.timelineAllOffline
          : l.timelineOnline(online);
      dot = others.isEmpty ? null : (online > 0 ? c.direct : c.offline);
    }

    final statusLine = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (route != null) ...[
          RouteGlyph(route, width: 24),
          const SizedBox(width: 6),
        ] else if (dot != null) ...[
          Container(
            width: 7,
            height: 7,
            decoration: BoxDecoration(shape: BoxShape.circle, color: dot),
          ),
          const SizedBox(width: 6),
        ],
        Flexible(
          child: Text(
            status,
            key: const ValueKey('conversation-status'),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: context.text.bodySmall,
          ),
        ),
      ],
    );

    void open() {
      if (member != null) {
        DeviceDetailPage.open(context, member.device.id);
      } else {
        AppShell.openDevices(context);
      }
    }

    final centred = !wide && !showBack;
    // A surface of its own, so that the click effect is drawn on the header
    // and goes away with it when the tap opens another page.
    return Material(
      color: c.fog,
      child: Container(
        width: double.infinity,
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: c.line)),
        ),
        child: SafeArea(
          bottom: false,
          child: Row(
            children: [
              if (showBack)
                Padding(
                  padding: const EdgeInsets.only(left: 4),
                  child: IconButton(
                    key: const ValueKey('conversation-back'),
                    tooltip: MaterialLocalizations.of(context)
                        .backButtonTooltip,
                    onPressed: () => AppScope.read(context).closeConversation(),
                    icon: const Icon(Icons.arrow_back_rounded),
                  ),
                ),
              Expanded(
                child: Semantics(
                  button: true,
                  child: InkWell(
                    key: const ValueKey('conversation-header'),
                    onTap: open,
                    mouseCursor: fbClickCursor,
                    child: Padding(
                      padding: EdgeInsets.fromLTRB(
                        showBack ? 4 : (wide ? 24 : 16),
                        wide ? 12 : 8,
                        wide ? 24 : 16,
                        wide ? 12 : 8,
                      ),
                      child: Column(
                        crossAxisAlignment: centred
                            ? CrossAxisAlignment.center
                            : CrossAxisAlignment.start,
                        children: [
                          Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              if (member != null) ...[
                                PlatformIcon(
                                  member.device.platform,
                                  size: wide ? 18 : 16,
                                  color: c.inkSoft,
                                ),
                                const SizedBox(width: 8),
                              ],
                              Flexible(
                                child: Text(
                                  title,
                                  key: const ValueKey('conversation-title'),
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: wide
                                      ? context.text.titleLarge
                                      : context.text.titleMedium,
                                ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 2),
                          statusLine,
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// On a wide window the timeline and the composer keep to a column this
/// wide (the "who and when" column plus about 800 for the entries), so
/// lines of text stay readable on a large screen.
const _contentMaxWidth = 960.0;

/// The selection bar's least height.
const _barHeight = 60.0;

double _sidePadding(BuildContext context, double width) {
  if (!context.isWide) return 12;
  final extra = (width - _contentMaxWidth) / 2;
  return extra > 24 ? extra : 24;
}

sealed class _Row {
  const _Row();

  /// The messages it shows, selected together; none for a day's heading.
  List<TimelineItem> get items => const [];
}

class _DayRow extends _Row {
  const _DayRow(this.day);

  final DateTime day;
}

class _ItemRow extends _Row {
  const _ItemRow(this.item, this.showMeta);

  final TimelineItem item;
  final bool showMeta;

  @override
  List<TimelineItem> get items => [item];
}

/// Pictures from one batch shown as one grid.
class _GridRow extends _Row {
  const _GridRow(this.items, this.showMeta);

  @override
  final List<FileItem> items;
  final bool showMeta;
}

/// Entries from one device less than this far apart are grouped: one
/// name and time for all of them.
const _groupWindow = Duration(minutes: 5);

/// The rows of the timeline, oldest first: a heading per day, and each
/// entry; pictures of one batch (two or more, whether they are here yet or
/// not: [inPictureGrid]) become one grid, the batch's other files follow
/// it as cards.
List<_Row> _timelineRows(List<TimelineItem> items) {
  final rows = <_Row>[];
  TimelineItem? previous;

  bool startsGroup(TimelineItem item) {
    final last = previous;
    final t = item.timestamp;
    final newDay =
        last == null ||
        last.timestamp.year != t.year ||
        last.timestamp.month != t.month ||
        last.timestamp.day != t.day;
    if (newDay) rows.add(_DayRow(t));
    return newDay ||
        last.id.author != item.id.author ||
        t.difference(last.timestamp).abs() >= _groupWindow;
  }

  var i = 0;
  while (i < items.length) {
    final item = items[i];
    final batch = item is FileItem ? item.batchId : null;
    if (batch != null && inPictureGrid(item)) {
      // The run of this batch from this device.
      var end = i + 1;
      while (end < items.length) {
        final next = items[end];
        if (next is! FileItem ||
            next.batchId != batch ||
            next.id.author != item.id.author) {
          break;
        }
        end++;
      }
      final run = items.sublist(i, end).cast<FileItem>();
      final pictures = run.where(inPictureGrid).toList();
      if (pictures.length >= 2) {
        rows.add(_GridRow(pictures, startsGroup(item)));
        previous = item;
        for (final other in run.where((f) => !inPictureGrid(f))) {
          rows.add(_ItemRow(other, startsGroup(other)));
          previous = other;
        }
        i = end;
        continue;
      }
    }
    rows.add(_ItemRow(item, startsGroup(item)));
    previous = item;
    i++;
  }
  return rows;
}

class _TimelineList extends StatefulWidget {
  const _TimelineList({
    super.key,
    required this.scope,
    required this.onAddDevice,
  });

  final Scope scope;
  final VoidCallback onAddDevice;

  @override
  State<_TimelineList> createState() => _TimelineListState();
}

class _TimelineListState extends State<_TimelineList> {
  final _scroll = ScrollController();

  /// Scrolled up further than this from the latest entry: new entries are
  /// counted instead of seen.
  static const _awayFrom = 120.0;

  /// The messages shown when last built, and the oldest of them: a
  /// message not among them (and not older: a page loaded further up) has
  /// just arrived.
  Set<ItemId> _shown = const {};
  ItemId? _oldest;
  int _unseen = 0;
  bool _away = false;
  bool _farAway = false;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_onScroll);
  }

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  void _onScroll() {
    // The list is reversed: offset 0 is the latest entry.
    final offset = _scroll.offset;
    final away = offset > _awayFrom;
    final far = offset > _scroll.position.viewportDimension * 1.5;
    if (away != _away || far != _farAway || (!away && _unseen > 0)) {
      setState(() {
        _away = away;
        _farAway = far;
        if (!away) _unseen = 0;
      });
    }
  }

  /// New messages: counted while scrolled away, wherever they land (one
  /// written while this device was offline goes in at the time it was
  /// written, not at the end); something sent from here brings the view
  /// back to the latest.
  void _noticeNew(AppController app) {
    final items = app.openItems;
    final first = _shown.isEmpty;
    final oldest = _oldest;
    final shown = _shown;
    _shown = {for (final i in items) i.id};
    _oldest = items.isEmpty ? null : items.first.id;
    if (first || items.isEmpty) return;
    final arrived = [
      for (final i in items)
        if (!shown.contains(i.id) &&
            (oldest == null || ItemId.byTimeline(i.id, oldest) > 0))
          i,
    ];
    if (arrived.isEmpty) return;
    if (arrived.any((i) => i.isMine || app.isSelf(i.id.author))) {
      _unseen = 0;
      WidgetsBinding.instance.addPostFrameCallback((_) => _jumpToLatest());
    } else if (_away) {
      _unseen += arrived.length;
    }
  }

  void _jumpToLatest() {
    if (!_scroll.hasClients) return;
    _scroll.animateTo(
      0,
      duration: const Duration(milliseconds: 300),
      curve: Curves.easeOutCubic,
    );
    setState(() => _unseen = 0);
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    _noticeNew(app);

    if (app.openItems.isEmpty) {
      return _EmptyConversation(
        scope: widget.scope,
        onAddDevice: widget.onAddDevice,
      );
    }

    final rows = _timelineRows(app.openItems);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final now = DateTime.now();

    final list = LayoutBuilder(
      builder: (context, constraints) {
        final side = _sidePadding(context, constraints.maxWidth);
        return NotificationListener<ScrollNotification>(
          onNotification: (n) {
            // Reversed: "far along" means near the oldest entry.
            if (n.metrics.extentAfter < 400 && app.openHasOlder) {
              app.loadOlder();
            }
            return false;
          },
          child: ListView.builder(
            key: PageStorageKey(('timeline', widget.scope)),
            controller: _scroll,
            reverse: true,
            padding: EdgeInsets.fromLTRB(side, 12, side, 16),
            itemCount: rows.length + (app.openHasOlder ? 1 : 0),
            itemBuilder: (context, index) {
              if (index == rows.length) {
                return Padding(
                  padding: const EdgeInsets.all(16),
                  child: Center(
                    child: Text(l.loadingOlder, style: context.text.bodySmall),
                  ),
                );
              }
              final row = rows[rows.length - 1 - index];
              return switch (row) {
                _DayRow(:final day) => _DayHeading(
                  text: formatDay(l, day, now, locale),
                ),
                // Page-storage keys, not plain keys: the text in an entry
                // has its own little scroll view, which would otherwise
                // share the timeline's saved offset and spring back from it.
                _ItemRow(:final item, :final showMeta) => TimelineEntry(
                  key: PageStorageKey(item.id),
                  item: item,
                  showMeta: showMeta,
                ),
                _GridRow(:final items, :final showMeta) => PictureGroupEntry(
                  key: PageStorageKey(('grid', items.first.id)),
                  items: items,
                  showMeta: showMeta,
                ),
              };
            },
          ),
        );
      },
    );

    final String? pill = _unseen > 0
        ? l.newEntries(_unseen)
        : _farAway
        ? l.jumpToLatest
        : null;
    return Stack(
      children: [
        list,
        if (pill != null)
          Positioned(
            left: 0,
            right: 0,
            bottom: 12,
            child: Center(
              child: _JumpPill(
                key: ValueKey(_unseen > 0 ? 'new-entries' : 'jump-latest'),
                label: pill,
                onTap: _jumpToLatest,
              ),
            ),
          ),
      ],
    );
  }
}

/// "↓ 3 new messages" / "↓ Back to latest", over the bottom of the list.
class _JumpPill extends StatelessWidget {
  const _JumpPill({super.key, required this.label, required this.onTap});

  final String label;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Material(
      color: c.ink,
      elevation: 3,
      shape: const StadiumBorder(),
      child: InkWell(
        onTap: onTap,
        mouseCursor: fbClickCursor,
        customBorder: const StadiumBorder(),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(12, 7, 16, 7),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(Icons.arrow_downward_rounded, size: 16, color: c.paper),
              const SizedBox(width: 6),
              Text(
                label,
                style: context.text.labelMedium!.copyWith(color: c.paper),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _DayHeading extends StatelessWidget {
  const _DayHeading({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(top: 20, bottom: 2),
      child: Center(
        child: Text(
          text,
          style: context.text.labelSmall!.copyWith(color: context.fb.inkFaint),
        ),
      ),
    );
  }
}

/// No messages here yet: what this conversation is for. With no other
/// device at all, the way to add one.
class _EmptyConversation extends StatelessWidget {
  const _EmptyConversation({required this.scope, required this.onAddDevice});

  final Scope scope;
  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final others = app.others;
    final alone = others.isEmpty;
    final deviceId =
        scope.deviceId ?? (others.length == 1 ? others.single.device.id : null);
    final String title;
    final String body;
    if (alone) {
      title = l.emptyAloneTitle;
      body = l.emptyAloneBody;
    } else {
      title = l.conversationEmptyTitle;
      body = deviceId != null && !scope.isAllDevices
          ? l.conversationEmptyDevice(app.nameOf(deviceId) ?? '')
          : l.conversationEmptyAll;
    }
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 360),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const RouteGlyph(PeerConnection.offline, width: 56),
              const SizedBox(height: 20),
              Text(
                title,
                style: context.text.titleMedium,
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 8),
              Text(
                body,
                style: context.text.bodyMedium!.copyWith(
                  color: context.fb.inkSoft,
                ),
                textAlign: TextAlign.center,
              ),
              if (alone) ...[
                const SizedBox(height: 20),
                FilledButton(onPressed: onAddDevice, child: Text(l.addDevice)),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// The send box of one conversation: text, an "add files" button, and the
/// files staged in it. Files added with "+", pasted or dropped on the
/// window wait here, removable one by one, until Send sends them together
/// with the text. What is sent here goes where the conversation says
/// ([AppController.targetFor]). With no other device it cannot be used and
/// offers to add one; in the conversation with a device that has left it
/// says so instead.
class Composer extends StatefulWidget {
  const Composer({super.key, required this.scope, this.bannersShown = false});

  final Scope scope;

  /// [HomeBanners] is on the same page, so a required update has its button
  /// there and the notice in place of the send box needs none.
  final bool bannersShown;

  /// The send box of [scope] is on screen and can send: files dropped on
  /// the window are staged there ([stageDropped]).
  static bool takesDrops(Scope scope) =>
      _ComposerState._shown[scope]?._takesDrops ?? false;

  /// Stages files dropped on the window in the send box of [scope] (they
  /// are referenced where they are, like pasted files) and puts the cursor
  /// in its text field. Answers false, staging nothing, when that box is
  /// not on screen or cannot send ([takesDrops]).
  static bool stageDropped(Scope scope, List<String> paths) {
    final box = _ComposerState._shown[scope];
    if (box == null || !box._takesDrops) return false;
    box._stage(paths);
    box._takeCursor();
    return true;
  }

  @override
  State<Composer> createState() => _ComposerState();
}

class _ComposerState extends State<Composer> {
  /// The send box on screen for each conversation, for a drop on the
  /// window ([Composer.stageDropped]). When the layout changes, the new box
  /// comes before the old one goes; the newest one counts.
  static final _shown = <Scope, _ComposerState>{};

  final _text = TextEditingController();
  late final _focus = FocusNode(onKeyEvent: _onKey);
  final List<String> _staged = [];

  /// The staged files that are copies the app made (a pasted picture, a
  /// phone's picked files: [SharedPayload.copies]): handed over when sent,
  /// deleted when removed from the box or left in it when the box goes
  /// away.
  final Set<String> _copies = {};
  final _stagedScroll = ScrollController();

  /// Kept for [dispose], where the widget tree can no longer be asked.
  late PlatformServices _platform;

  /// Room for the staged files above the text field: two and a half rows
  /// of them (a row is 34 high, 6 apart, under 6 of padding).
  static const _stagedMaxHeight = 6 + 34 + 6 + 34 + 6 + 17.0;
  bool _sending = false;

  @override
  void initState() {
    super.initState();
    _text.addListener(() => setState(() {}));
    _shown[widget.scope] = this;
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _platform = AppScope.platformOf(context);
  }

  /// The box goes away with its conversation (another one is opened, a
  /// phone goes back to the list, or the window switches between the wide
  /// and the narrow layout): copies still in it are deleted, like other
  /// staged files are forgotten.
  @override
  void dispose() {
    if (_shown[widget.scope] == this) _shown.remove(widget.scope);
    final copies = [
      for (final path in _staged)
        if (_copies.contains(path)) path,
    ];
    if (copies.isNotEmpty) unawaited(_platform.discardCopies(copies));
    _text.dispose();
    _focus.dispose();
    _stagedScroll.dispose();
    super.dispose();
  }

  /// "Remove" on a staged file; a copy the app made is deleted as well.
  void _unstage(String path) {
    setState(() => _staged.remove(path));
    if (_copies.remove(path)) unawaited(_platform.discardCopies([path]));
  }

  /// A staged picture, large, to check it is the right one. The box and
  /// what is in it stay as they are; a computer's cursor comes back to the
  /// text field.
  Future<void> _view(String path) async {
    await StagedPictureViewer.show(context, path);
    if (mounted && _platform.isDesktop) _focus.requestFocus();
  }

  /// Something can be sent from here, so a drop on the window is staged.
  bool get _takesDrops {
    if (!mounted) return false;
    final app = AppScope.read(context);
    return app.targetFor(widget.scope) != null &&
        !(app.updates?.sendingBlocked ?? false);
  }

  /// Puts [paths] in the box after what is there; a path already in it is
  /// not added twice. [copies]: they are copies the app made. The box is
  /// hidden while messages are being selected; that ends, so what was added
  /// is seen.
  void _stage(List<String> paths, {bool copies = false}) {
    SelectionScope.maybeRead(context)?.end();
    setState(() {
      for (final p in paths) {
        if (_staged.contains(p)) continue;
        _staged.add(p);
        if (copies) _copies.add(p);
      }
    });
  }

  /// Puts the cursor in the text field, in the next frame if the box was
  /// hidden until now and cannot take it yet.
  void _takeCursor() {
    if (_focus.canRequestFocus) {
      _focus.requestFocus();
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  /// Computers: Enter sends and Shift+Enter starts a new line; with "Press
  /// Enter to send" off in the settings, Enter starts a new line and
  /// Ctrl+Enter (Command+Enter on a Mac) sends.
  ///
  /// The field is multiline with the "new line" action, so the system's
  /// text input inserts the line break for any Enter this lets through
  /// (Windows and macOS only do that for a field with that action; with no
  /// action, Shift+Enter did nothing). The Enter that sends is taken here
  /// first. While an input method is composing (pinyin not yet turned into
  /// characters), Enter belongs to it and is let through.
  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    final platform = AppScope.platformOf(context);
    if (!platform.isDesktop) return KeyEventResult.ignored;
    final key = event.logicalKey;
    if (key != LogicalKeyboardKey.enter &&
        key != LogicalKeyboardKey.numpadEnter) {
      return KeyEventResult.ignored;
    }
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final mac = platform.isMacOS;
    // Ctrl, or Command on a Mac: the key that sends with the setting off.
    final command = mac ? keys.isMetaPressed : keys.isControlPressed;
    final otherModifier =
        keys.isShiftPressed ||
        keys.isAltPressed ||
        (mac ? keys.isControlPressed : keys.isMetaPressed);
    final enterSends = AppScope.read(context).uiPrefs.enterSends;
    final sends = enterSends
        ? !command && !otherModifier
        : command && !otherModifier;
    if (!sends) return KeyEventResult.ignored;
    final composing = _text.value.composing;
    if (composing.isValid && !composing.isCollapsed) {
      return KeyEventResult.ignored;
    }
    if (event is KeyDownEvent) _send();
    return KeyEventResult.handled;
  }

  bool get _canSend =>
      !_sending && (_text.text.trim().isNotEmpty || _staged.isNotEmpty);

  Future<void> _send() async {
    if (!_canSend) return;
    final app = AppScope.read(context);
    final to = app.targetFor(widget.scope);
    if (to == null) return;
    final text = _text.text.trim();
    final files = [..._staged];
    final copies = {..._copies};
    setState(() {
      _sending = true;
      _text.clear();
      _staged.clear();
      _copies.clear();
    });
    // Files referenced where they are, and copies the app made (pasted
    // pictures), which the core takes over.
    final referenced = [
      for (final f in files)
        if (!copies.contains(f)) f,
    ];
    final handedOver = [
      for (final f in files)
        if (copies.contains(f)) f,
    ];
    // What has not gone out yet goes back into the box when a send fails,
    // so nothing the user typed or staged is lost. The core checks a
    // hand-over before it moves anything, so a copy that goes back is
    // normally still where it was.
    final unsent = [...files];
    try {
      if (referenced.isNotEmpty) {
        await app.sendFiles(referenced, to, from: widget.scope);
        unsent.removeWhere(referenced.contains);
      }
      if (handedOver.isNotEmpty) {
        await app.sendFiles(
          handedOver,
          to,
          appCopies: true,
          from: widget.scope,
        );
        unsent.removeWhere(handedOver.contains);
      }
      if (text.isNotEmpty) await app.sendText(text, to, from: widget.scope);
    } on BackendException catch (e) {
      if (mounted) {
        _restoreUnsent(text, unsent, copies);
        showErrorSnackBar(context, e.code, e.message);
      } else {
        // The box is gone; nothing will send these any more.
        final left = [
          for (final f in unsent)
            if (copies.contains(f)) f,
        ];
        if (left.isNotEmpty) unawaited(_platform.discardCopies(left));
      }
    } finally {
      if (mounted) setState(() => _sending = false);
      _focus.requestFocus();
    }
  }

  /// Puts unsent text and files back, ahead of anything typed meanwhile;
  /// those among [copies] stay marked as copies. As in [_stage], the box is
  /// shown again.
  void _restoreUnsent(String text, List<String> files, Set<String> copies) {
    SelectionScope.maybeRead(context)?.end();
    setState(() {
      _copies.addAll(files.where(copies.contains));
      if (text.isNotEmpty) {
        final typed = _text.text;
        final restored = typed.isEmpty ? text : '$text\n$typed';
        _text.value = TextEditingValue(
          text: restored,
          selection: TextSelection.collapsed(offset: restored.length),
        );
      }
      _staged.insertAll(0, files.where((f) => !_staged.contains(f)));
    });
  }

  /// "+": the picked files are staged, like a paste. On a phone, photos are
  /// prepared first (unless sent as originals).
  Future<void> _attach() async {
    final app = AppScope.read(context);
    if (app.targetFor(widget.scope) == null) return;
    final platform = AppScope.platformOf(context);
    // Phones: ask Photos or Files first.
    var photos = false;
    // Photos are converted into a widely usable form unless the user asks
    // for originals in this sheet; the choice is remembered.
    var originals = app.uiPrefs.photosAsOriginals;
    if (platform.isAndroid || platform.isIOS) {
      final l = L10n.of(context);
      final choice = await showModalBottomSheet<bool>(
        context: context,
        useRootNavigator: true,
        builder: (context) => SafeArea(
          child: StatefulBuilder(
            builder: (context, setSheetState) => Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                ListTile(
                  leading: const Icon(Icons.photo_library_outlined),
                  title: Text(l.pickPhotos),
                  onTap: () => Navigator.pop(context, true),
                ),
                ListTile(
                  leading: const Icon(Icons.folder_outlined),
                  title: Text(l.pickFiles),
                  onTap: () => Navigator.pop(context, false),
                ),
                if (platform.canPreparePhotos)
                  ListTile(
                    key: const ValueKey('photos-as-originals-row'),
                    leading: const Icon(
                      Icons.photo_size_select_actual_outlined,
                    ),
                    title: Text(l.photosAsOriginals),
                    subtitle: Text(l.photosAsOriginalsHint),
                    trailing: FbSwitch(
                      key: const ValueKey('photos-as-originals'),
                      value: originals,
                      onChanged: (value) => setSheetState(() {
                        originals = value;
                        app.setUiPrefs(
                          app.uiPrefs.copyWith(photosAsOriginals: value),
                        );
                      }),
                    ),
                    onTap: () => setSheetState(() {
                      originals = !originals;
                      app.setUiPrefs(
                        app.uiPrefs.copyWith(photosAsOriginals: originals),
                      );
                    }),
                  ),
              ],
            ),
          ),
        ),
      );
      if (choice == null) return;
      photos = choice;
    }
    var paths = photos
        ? await platform.pickPhotos()
        : await platform.pickFiles();
    // Phones pick copies in the app's outbox, which Send hands over to the
    // core; computers pick the files where they are.
    final copies = !platform.isDesktop;
    if (paths.isEmpty) return;
    if (photos) {
      paths = await preparePhotosForSending(
        platform,
        paths,
        convert: !originals && platform.canPreparePhotos,
        originals: originals,
      );
    }
    if (!mounted) {
      // The box is gone; nothing will send these.
      if (copies) unawaited(platform.discardCopies(paths));
      return;
    }
    _stage(paths, copies: copies);
    // A computer's cursor goes to the text, so Enter sends. A phone keeps
    // its keyboard down until the user taps the field.
    if (platform.isDesktop) _takeCursor();
  }

  /// Paste (Command-V on a Mac, Ctrl+V elsewhere): files copied in the
  /// file manager (Finder, Explorer) and a copied picture (a screenshot,
  /// "Copy image") are staged; text goes into the field.
  Future<void> _paste() async {
    final platform = AppScope.platformOf(context);
    final payload = await platform.readClipboard();
    if (!mounted) {
      if (payload.copies) unawaited(platform.discardCopies(payload.paths));
      return;
    }
    if (payload.paths.isNotEmpty) {
      _stage(payload.paths, copies: payload.copies);
      return;
    }
    final text = payload.text;
    if (text == null || text.isEmpty) return;
    final selection = _text.selection;
    final value = _text.text;
    final start = selection.isValid ? selection.start : value.length;
    final end = selection.isValid ? selection.end : value.length;
    _text.value = TextEditingValue(
      text: value.replaceRange(start, end, text),
      selection: TextSelection.collapsed(offset: start + text.length),
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final platform = AppScope.platformOf(context);
    final desktop = platform.isDesktop;
    final scope = widget.scope;
    final target = app.targetFor(scope);
    final alone = app.others.isEmpty;

    // A device that has left: its conversation stays, read-only, and can
    // be deleted as a whole.
    final gone = scope.deviceId;
    if (gone != null && target == null && !alone) {
      final name = app.nameOf(gone) ?? l.removedDevice;
      return _ComposerNote(
        key: const ValueKey('composer-read-only'),
        text: l.composerReadOnly(name),
        action: TextButton(
          key: const ValueKey('delete-conversation'),
          style: TextButton.styleFrom(foregroundColor: c.danger),
          onPressed: () => confirmDeleteConversation(context, scope, name),
          child: Text(l.deleteConversation),
        ),
      );
    }

    // This version must be updated before it can send: the notice takes the
    // box's place. What was typed or staged stays here and is back once the
    // block lifts. (AppController refuses the sends themselves.)
    final updates = app.updates;
    if (updates != null && updates.sendingBlocked) {
      if (widget.bannersShown) {
        return _ComposerNote(
          key: const ValueKey('composer-update-required'),
          icon: Icons.upgrade_rounded,
          text: l.updateRequiredNotice,
        );
      }
      // A phone's open conversation has no banner: the button is here.
      final busy =
          updates.phase == UpdatePhase.checking ||
          updates.phase == UpdatePhase.downloading ||
          updates.phase == UpdatePhase.installing;
      // "Update" with only the remembered state checks first; a failed
      // check is said here too.
      final checkFailed =
          updates.available == null &&
          updates.lastCheck == UpdateCheckResult.failed;
      return _ComposerNote(
        key: const ValueKey('composer-update-required'),
        icon: Icons.upgrade_rounded,
        text: checkFailed ? l.updateCheckFailed : l.updateRequiredNotice,
        action: TextButton(
          key: const ValueKey('composer-update-action'),
          onPressed: busy || !updates.supported ? null : updates.startUpdate,
          child: Text(
            checkFailed
                ? l.retry
                : updates.mode == UpdateMode.download
                ? l.download
                : l.updateInstall,
          ),
        ),
      );
    }

    final String hint;
    if (target == null) {
      hint = l.composerAlone;
    } else if (target.isAll) {
      hint = l.composerHintAll;
    } else {
      final id = target.devices!.single;
      hint = l.composerHintTo(app.nameOf(id) ?? '');
    }

    final field = TextField(
      controller: _text,
      focusNode: _focus,
      enabled: target != null,
      minLines: 1,
      maxLines: 6,
      keyboardType: TextInputType.multiline,
      textInputAction: TextInputAction.newline,
      style: context.text.bodyLarge!.copyWith(fontSize: 15),
      decoration: InputDecoration(
        hintText: hint,
        filled: false,
        border: InputBorder.none,
        enabledBorder: InputBorder.none,
        focusedBorder: InputBorder.none,
        contentPadding: const EdgeInsets.symmetric(vertical: 10),
      ),
    );

    final box = Container(
      decoration: BoxDecoration(
        color: c.paper,
        borderRadius: BorderRadius.circular(FbShape.entry),
        border: Border.all(color: _focus.hasFocus ? c.ink : c.line),
      ),
      padding: const EdgeInsets.fromLTRB(4, 4, 6, 4),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (_staged.isNotEmpty)
            // Two and a half rows at most, so many staged files do not
            // push the conversation off the window; the rest scroll, and
            // the half row shows that there are more.
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: _stagedMaxHeight),
              child: Scrollbar(
                controller: _stagedScroll,
                child: SingleChildScrollView(
                  key: const ValueKey('staged-files'),
                  controller: _stagedScroll,
                  padding: const EdgeInsets.fromLTRB(8, 6, 4, 2),
                  child: Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      for (final path in _staged)
                        _StagedFile(
                          key: ValueKey(('staged', path)),
                          path: path,
                          onRemove: () => _unstage(path),
                          onView: () => _view(path),
                        ),
                    ],
                  ),
                ),
              ),
            ),
          Row(
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              IconButton(
                tooltip: l.attachFiles,
                onPressed: target == null ? null : _attach,
                icon: const Icon(Icons.add_rounded, size: 22),
              ),
              const SizedBox(width: 2),
              Expanded(child: field),
              const SizedBox(width: 6),
              // Alone with nothing here yet, the empty page above already
              // offers "Add device"; one such button is enough.
              if (target == null && app.openItems.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(bottom: 2),
                  child: FilledButton(
                    key: const ValueKey('composer-add-device'),
                    onPressed: () => AppShell.addDevice(context),
                    child: Text(l.addDevice),
                  ),
                )
              else
                Padding(
                  padding: const EdgeInsets.only(bottom: 2),
                  child: IconButton.filled(
                    tooltip: l.send,
                    onPressed: _canSend ? _send : null,
                    icon: const Icon(Icons.arrow_upward_rounded, size: 20),
                    style: IconButton.styleFrom(
                      backgroundColor: c.ink,
                      foregroundColor: c.paper,
                      disabledBackgroundColor: c.raised,
                      disabledForegroundColor: c.inkFaint,
                      minimumSize: const Size(36, 36),
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(FbShape.control),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        ],
      ),
    );

    return _BottomFrame(
      child: Focus(
        onFocusChange: (_) => setState(() {}),
        child: CallbackShortcuts(
          bindings: {
            // Enter and Shift+Enter: _onKey.
            // Paste: Command-V on a Mac, Ctrl+V elsewhere.
            if (desktop) ...{
              SingleActivator(
                LogicalKeyboardKey.keyV,
                control: !platform.isMacOS,
                meta: platform.isMacOS,
              ): _paste,
            },
          },
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [box],
          ),
        ),
      ),
    );
  }
}

/// Where the send box and the selection bar sit: along the bottom of the
/// conversation, in the messages' column.
class _BottomFrame extends StatelessWidget {
  const _BottomFrame({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) {
    final wide = context.isWide;
    return Container(
      color: context.fb.fog,
      child: SafeArea(
        top: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(
            wide ? 24 : 12,
            4,
            wide ? 24 : 12,
            wide ? 16 : 10,
          ),
          child: Align(
            alignment: Alignment.center,
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth: wide ? _contentMaxWidth : double.infinity,
              ),
              child: child,
            ),
          ),
        ),
      ),
    );
  }
}

/// In place of the send box while messages are being selected: how many
/// are, and what can be done with them. "Forward" is there only when it
/// applies to all of them ([forwarder]). Once either is confirmed the
/// selection is over, and with it this bar; the work goes on without it.
class _SelectionBar extends StatelessWidget {
  const _SelectionBar();

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final selection = SelectionScope.maybeOf(context)!;
    // What is selected and still there, in the order of the timeline.
    final units = [
      for (final row in _timelineRows(AppScope.of(context).openItems))
        if (row.items.isNotEmpty && selection.contains(row.items)) row.items,
    ];
    final items = [for (final unit in units) ...unit];
    final forward = forwarder(context, units);
    // The conversation may have gone while the question was open.
    void confirmed() {
      if (context.mounted) selection.end();
    }

    return _BottomFrame(
      key: const ValueKey('selection-bar'),
      child: Container(
        decoration: BoxDecoration(
          color: c.paper,
          borderRadius: BorderRadius.circular(FbShape.entry),
          border: Border.all(color: c.line),
        ),
        padding: const EdgeInsets.all(4),
        // As high as the send box with one line in it.
        constraints: const BoxConstraints(minHeight: _barHeight),
        child: Row(
          children: [
            TextButton(
              key: const ValueKey('selection-cancel'),
              onPressed: selection.end,
              child: Text(l.cancel),
            ),
            const SizedBox(width: 4),
            Expanded(
              child: Semantics(
                liveRegion: true,
                child: Text(
                  l.selectedCount(items.length),
                  key: const ValueKey('selection-count'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
                ),
              ),
            ),
            if (forward != null || items.isEmpty)
              TextButton(
                key: const ValueKey('selection-forward'),
                onPressed: forward == null
                    ? null
                    : () => forward(onConfirmed: confirmed),
                child: Text(l.forward),
              ),
            Builder(
              builder: (button) => TextButton(
                key: const ValueKey('selection-delete'),
                style: TextButton.styleFrom(foregroundColor: c.danger),
                // The two ways to delete, as in a message's own menu.
                onPressed: items.isEmpty
                    ? null
                    : () => showActionMenu(
                        button,
                        anchor: globalRectOf(button),
                        actions: deleteActions(
                          button,
                          items,
                          onConfirmed: confirmed,
                        ),
                      ),
                child: Text(l.delete),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// "Delete conversation", after a confirmation that says what goes.
Future<void> confirmDeleteConversation(
  BuildContext context,
  Scope scope,
  String name,
) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  final ok = await showFbDialog<bool>(
    context: context,
    builder: (context) => FbAlertDialog(
      key: const ValueKey('delete-conversation-confirm'),
      title: Text(l.deleteConversationTitle(name)),
      content: Text(l.deleteConversationBody),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context, false),
        ),
        FbDialogAction(
          key: const ValueKey('delete-conversation-go'),
          label: l.deleteConversationConfirm,
          primary: true,
          destructive: true,
          onPressed: () => Navigator.pop(context, true),
        ),
      ],
    ),
  );
  if (ok != true) return;
  try {
    await app.deleteConversation(scope);
  } on BackendException catch (e) {
    messenger.showSnackBar(SnackBar(content: Text(errorText(l, e.code))));
  }
}

/// In place of the send box: why nothing can be sent here, and what can be
/// done instead ([action]).
class _ComposerNote extends StatelessWidget {
  const _ComposerNote({
    super.key,
    required this.text,
    this.action,
    this.icon = Icons.link_off_rounded,
  });

  final String text;
  final Widget? action;
  final IconData icon;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final wide = context.isWide;
    return Container(
      color: c.fog,
      child: SafeArea(
        top: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(
            wide ? 24 : 12,
            8,
            wide ? 24 : 12,
            wide ? 16 : 12,
          ),
          child: Align(
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth: wide ? _contentMaxWidth : double.infinity,
              ),
              child: Container(
                padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(FbShape.entry),
                  border: Border.all(color: c.line),
                ),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Icon(icon, size: 18, color: c.inkFaint),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            text,
                            style: context.text.bodyMedium!.copyWith(
                              color: c.inkSoft,
                            ),
                          ),
                          // Under the words, so a phone keeps them readable.
                          if (action != null) ...[
                            const SizedBox(height: 4),
                            action!,
                          ],
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// One staged file in the send box: a small picture of it (pictures), or
/// the icon of its kind (a folder's for a folder), its name, and "Remove".
class _StagedFile extends StatefulWidget {
  const _StagedFile({
    super.key,
    required this.path,
    required this.onRemove,
    required this.onView,
  });

  final String path;
  final VoidCallback onRemove;

  /// A click or tap on a picture whose small picture is shown: open it
  /// large.
  final VoidCallback onView;

  @override
  State<_StagedFile> createState() => _StagedFileState();
}

class _StagedFileState extends State<_StagedFile> {
  /// The small picture's side; with the chip's padding it keeps the row as
  /// high as the "Remove" button does (34).
  static const _thumb = 26.0;

  /// The path is a folder (dropped, or pasted from the file manager).
  bool _folder = false;

  /// The small picture is on screen, so the picture can be decoded and a
  /// click shows it large ([_StagedFile.onView]).
  bool _shown = false;

  /// The part that opens the picture is under the pointer, pressed, or has
  /// the keyboard's focus.
  bool _hovered = false;
  bool _pressed = false;
  bool _focused = false;

  void _mark({bool? hovered, bool? pressed, bool? focused}) {
    if (!mounted) return;
    setState(() {
      _hovered = hovered ?? _hovered;
      _pressed = pressed ?? _pressed;
      _focused = focused ?? _focused;
    });
  }

  /// Called while the small picture is built: the first frame decoded
  /// makes the chip clickable, from the next frame on.
  void _noteFrame() {
    if (_shown) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_shown) setState(() => _shown = true);
    });
  }

  @override
  void initState() {
    super.initState();
    unawaited(_checkFolder());
  }

  Future<void> _checkFolder() async {
    final folder = await FileSystemEntity.isDirectory(widget.path);
    if (folder && mounted) setState(() => _folder = true);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    // A folder's path may end with a separator.
    final trimmed = widget.path.replaceFirst(RegExp(r'[\\/]+$'), '');
    final name = fileNameOf(trimmed.isEmpty ? widget.path : trimmed);
    final picture = !_folder && isImageFile(name, '');
    final icon = Icon(
      _folder
          ? Icons.folder_outlined
          : fileIconData(picture ? 'image/' : '', name),
      size: 15,
      color: c.inkSoft,
    );
    final Widget leading;
    if (picture) {
      // Decoded small (twice the side, the longer edge fitted), never at
      // full size, and only once the file is known to be safe to decode.
      final px = (_thumb * MediaQuery.devicePixelRatioOf(context) * 2).round();
      leading = ClipRRect(
        borderRadius: BorderRadius.circular(4),
        child: SizedBox.square(
          dimension: _thumb,
          child: SafeImage(
            key: const ValueKey('staged-thumbnail'),
            path: widget.path,
            image: ResizeImage(
              FileImage(File(widget.path)),
              width: px,
              height: px,
              policy: ResizeImagePolicy.fit,
            ),
            width: _thumb,
            height: _thumb,
            fit: BoxFit.cover,
            fallback: Center(child: icon),
            // The icon until the small picture is decoded.
            frameBuilder: (context, child, frame, sync) {
              if (frame == null && !sync) return Center(child: icon);
              _noteFrame();
              return child;
            },
          ),
        ),
      );
    } else {
      leading = icon;
    }
    final l = L10n.of(context);
    // The picture and its name; a picture shown small opens large.
    Widget label = Padding(
      padding: EdgeInsets.fromLTRB(picture ? 4 : 8, 4, 0, 4),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          leading,
          const SizedBox(width: 6),
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 200),
            child: Text(
              name,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: context.text.labelMedium,
            ),
          ),
        ],
      ),
    );
    final viewable = picture && _shown;
    if (viewable) {
      label = Semantics(
        button: true,
        child: Material(
          type: MaterialType.transparency,
          child: InkWell(
            key: const ValueKey('staged-view'),
            onTap: widget.onView,
            mouseCursor: fbClickCursor,
            // The InkWell paints nothing itself: it would cover only this
            // part of the chip. The whole chip changes colour instead.
            overlayColor: const WidgetStatePropertyAll(Colors.transparent),
            splashFactory: NoSplash.splashFactory,
            onHover: (on) => _mark(hovered: on),
            onHighlightChanged: (on) => _mark(pressed: on),
            onFocusChange: (on) => _mark(focused: on),
            child: label,
          ),
        ),
      );
      // A computer names what a click does; a phone just taps.
      if (AppScope.platformOf(context).isDesktop) {
        label = Tooltip(message: l.view, child: label);
      }
    }
    // Pointed at, pressed or reached with the keyboard: the whole chip
    // takes the theme's hover fill.
    final lit = viewable && (_hovered || _pressed || _focused);
    return Container(
      key: const ValueKey('staged-chip'),
      padding: const EdgeInsets.only(right: 2),
      decoration: BoxDecoration(
        color: lit ? c.raised : c.fog,
        borderRadius: BorderRadius.circular(FbShape.control),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          label,
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 4),
            child: IconButton(
              tooltip: l.removeAttachment,
              onPressed: widget.onRemove,
              icon: const Icon(Icons.close_rounded, size: 14),
              style: IconButton.styleFrom(
                minimumSize: const Size(26, 26),
                padding: EdgeInsets.zero,
                tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Files being read and hashed before their entries can appear. The rest of
/// the screen stays usable meanwhile.
class _PreparingBar extends StatelessWidget {
  const _PreparingBar();

  @override
  Widget build(BuildContext context) {
    final preparing = AppScope.of(context).preparing.values.toList();
    if (preparing.isEmpty) return const SizedBox.shrink();
    final l = L10n.of(context);
    final filesTotal = preparing.fold<int>(0, (s, p) => s + p.filesTotal);
    final filesDone = preparing.fold<int>(0, (s, p) => s + p.filesDone);
    final bytesTotal = preparing.fold<int>(0, (s, p) => s + p.bytesTotal);
    final bytesDone = preparing.fold<int>(0, (s, p) => s + p.bytesDone);
    final fraction = bytesTotal == 0 ? 0.0 : bytesDone / bytesTotal;
    final percent = (fraction * 100).floor();
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 4, 16, 4),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            filesTotal > 1
                ? l.preparingSend(
                    (filesDone + 1).clamp(1, filesTotal),
                    filesTotal,
                    percent,
                  )
                : l.preparingSendOne(percent),
            style: context.text.bodySmall,
          ),
          const SizedBox(height: 4),
          LinearProgressIndicator(value: fraction),
        ],
      ),
    );
  }
}

/// One plain sentence when this device's link to the others needs the
/// user: another device removed it (adding it again brings it back).
class _CircleBanner extends StatelessWidget {
  const _CircleBanner({required this.onAddDevice});

  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final alert = app.alert;
    final String text;
    final List<Widget> actions;
    switch (alert) {
      case null:
        return const SizedBox.shrink();
      case RemovedAlert():
        text = l.removedBanner;
        actions = [
          TextButton(onPressed: onAddDevice, child: Text(l.addDevice)),
          TextButton(onPressed: app.dismissAlert, child: Text(l.gotIt)),
        ];
    }
    return Container(
      key: const ValueKey('circle-banner'),
      margin: const EdgeInsets.fromLTRB(16, 4, 16, 4),
      padding: const EdgeInsets.fromLTRB(14, 10, 8, 4),
      decoration: BoxDecoration(
        color: c.paper,
        borderRadius: BorderRadius.circular(FbShape.control),
        border: Border.all(color: c.inkFaint),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(Icons.link_off_rounded, size: 18, color: c.inkSoft),
              const SizedBox(width: 10),
              Expanded(child: Text(text, style: context.text.bodyMedium)),
            ],
          ),
          if (actions.isNotEmpty)
            Wrap(alignment: WrapAlignment.end, children: actions)
          else
            const SizedBox(height: 6),
        ],
      ),
    );
  }
}

/// Shown while the relay the settings select has been out of reach for a
/// while ([AppController.relayDown]): only devices on the same network can
/// be reached. Goes away by itself once the relay is back.
class _RelayDownBanner extends StatelessWidget {
  const _RelayDownBanner();

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    if (!app.relayDown) return const SizedBox.shrink();
    return Container(
      key: const ValueKey('relay-down-banner'),
      margin: const EdgeInsets.fromLTRB(16, 4, 16, 4),
      padding: const EdgeInsets.fromLTRB(14, 10, 8, 4),
      decoration: BoxDecoration(
        color: c.paper,
        borderRadius: BorderRadius.circular(FbShape.control),
        border: Border.all(color: c.inkFaint),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(Icons.cloud_off_outlined, size: 18, color: c.inkSoft),
              const SizedBox(width: 10),
              Expanded(
                child: Text(l.relayDownNotice, style: context.text.bodyMedium),
              ),
            ],
          ),
          Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: () => AppShell.openAdvancedSettings(context),
              child: Text(l.relayDownAction),
            ),
          ),
        ],
      ),
    );
  }
}

/// A newer FerryBeam ([UpdateController.bannerVisible]): which version, the
/// one button that gets it ("Update" where the app installs it itself or
/// opens the App Store, "Download" where the browser gets the package),
/// "What’s new" when the version has notes, and for an ordinary update
/// "Later", which hides it until a later version (Settings > About keeps
/// it). An important update is soft blue with a filled button, a required
/// one soft amber and says what it stops; neither has "Later". While the
/// update downloads and installs, how far it is.
class _UpdateBanner extends StatelessWidget {
  const _UpdateBanner();

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final updates = app.updates;
    final version = updates?.offeredVersion;
    if (updates == null || version == null || !updates.bannerVisible) {
      return const SizedBox.shrink();
    }
    final update = updates.offered;
    final urgent = updates.urgency.urgent;
    final required = updates.sendingBlocked;
    // The three levels at a glance: plain paper, a soft blue, a soft amber
    // (the palette's own tints).
    final (ground, accent) = required
        ? (c.relaySoft, c.relay)
        : urgent
        ? (c.bluetoothSoft, c.bluetooth)
        : (c.paper, c.ink);
    final plainStyle = TextButton.styleFrom(foregroundColor: accent);
    final filledStyle = FilledButton.styleFrom(
      backgroundColor: accent,
      foregroundColor: c.paper,
      minimumSize: const Size(0, 36),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
    );
    Widget mainAction(String label) => urgent
        ? FilledButton(
            key: const ValueKey('update-banner-action'),
            style: filledStyle,
            onPressed: updates.startUpdate,
            child: Text(label),
          )
        : TextButton(
            key: const ValueKey('update-banner-action'),
            onPressed: updates.startUpdate,
            child: Text(label),
          );
    final notes = update == null ? null : updateNotesFor(context, update);
    final later = TextButton(
      key: const ValueKey('update-banner-later'),
      onPressed: updates.dismiss,
      child: Text(l.updateLater),
    );
    final whatsNew = TextButton(
      key: const ValueKey('update-banner-notes'),
      style: plainStyle,
      onPressed: () => showUpdateNotes(context, update!.version, notes!),
      child: Text(l.updateNotes),
    );
    final String text;
    final List<Widget> actions;
    double? fraction;
    switch (updates.phase) {
      case UpdatePhase.downloading:
        fraction = updates.progress ?? 0;
        text = l.updateDownloading((fraction * 100).floor());
        actions = const [];
      case UpdatePhase.installing:
        text = l.updateInstalling;
        actions = const [];
      case UpdatePhase.failed:
        text = l.updateFailed;
        actions = [mainAction(l.retry), if (!urgent) later];
      // Only a remembered urgent update: "Update" checks again first.
      case UpdatePhase.checking when update == null:
        text = l.updateChecking;
        actions = const [];
      case UpdatePhase.idle || UpdatePhase.checking:
        final checkFailed =
            update == null && updates.lastCheck == UpdateCheckResult.failed;
        text = checkFailed
            ? l.updateCheckFailed
            : required
            ? l.updateBannerRequired(version)
            : urgent
            ? l.updateBannerImportant(version)
            : l.updateBanner(version);
        actions = [
          if (notes != null) whatsNew,
          mainAction(
            checkFailed
                ? l.retry
                : updates.mode == UpdateMode.download
                ? l.download
                : l.updateInstall,
          ),
          if (!urgent) later,
        ];
    }
    return Container(
      key: const ValueKey('update-banner'),
      margin: const EdgeInsets.fromLTRB(16, 4, 16, 4),
      padding: urgent
          ? const EdgeInsets.fromLTRB(14, 12, 10, 10)
          : const EdgeInsets.fromLTRB(14, 10, 8, 4),
      decoration: BoxDecoration(
        color: ground,
        borderRadius: BorderRadius.circular(FbShape.control),
        border: Border.all(
          color: urgent ? accent.withValues(alpha: 0.35) : c.inkFaint,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                Icons.upgrade_rounded,
                size: 18,
                color: urgent ? accent : c.inkSoft,
              ),
              const SizedBox(width: 10),
              Expanded(child: Text(text, style: context.text.bodyMedium)),
            ],
          ),
          if (fraction != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(28, 8, 6, 0),
              child: LinearProgressIndicator(
                key: const ValueKey('update-banner-progress'),
                value: fraction,
                color: accent,
                backgroundColor: urgent ? accent.withValues(alpha: 0.2) : null,
              ),
            ),
          if (actions.isNotEmpty)
            Padding(
              padding: EdgeInsets.only(top: urgent ? 6 : 0),
              child: Wrap(
                alignment: WrapAlignment.end,
                spacing: urgent ? 6 : 0,
                children: actions,
              ),
            )
          else
            const SizedBox(height: 6),
        ],
      ),
    );
  }
}

/// Shown once when received files take a lot of space (over 5 GB) or the
/// device is running out of room: where to clean up. Never deletes
/// anything by itself.
class _StorageBanner extends StatelessWidget {
  const _StorageBanner();

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    if (!app.storageReminder) return const SizedBox.shrink();
    final usage = app.storage?.totalBytes ?? 0;
    final lowDisk = app.storage?.lowSpace ?? false;
    final text = lowDisk
        ? l.storageReminderLowDisk
        : l.storageReminder(formatBytes(usage));
    return Container(
      key: const ValueKey('storage-banner'),
      margin: const EdgeInsets.fromLTRB(16, 4, 16, 4),
      padding: const EdgeInsets.fromLTRB(14, 10, 8, 4),
      decoration: BoxDecoration(
        color: c.paper,
        borderRadius: BorderRadius.circular(FbShape.control),
        border: Border.all(color: c.inkFaint),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(Icons.inventory_2_outlined, size: 18, color: c.inkSoft),
              const SizedBox(width: 10),
              Expanded(child: Text(text, style: context.text.bodyMedium)),
            ],
          ),
          Wrap(
            alignment: WrapAlignment.end,
            children: [
              TextButton(
                onPressed: () {
                  app.dismissStorageReminder();
                  AppShell.openSettings(context);
                },
                child: Text(l.storageReminderAction),
              ),
              TextButton(
                onPressed: app.dismissStorageReminder,
                child: Text(l.gotIt),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
