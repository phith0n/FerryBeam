import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../shell.dart';
import '../devices/remove_device.dart';
import '../../state/app_controller.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';
import 'entries.dart';
import 'send_to.dart';

class TimelinePage extends StatefulWidget {
  const TimelinePage({super.key, required this.onAddDevice});

  /// Opens the "add a device" flow on the Devices page.
  final VoidCallback onAddDevice;

  @override
  State<TimelinePage> createState() => _TimelinePageState();
}

class _TimelinePageState extends State<TimelinePage> {
  bool _dropHover = false;

  Future<void> _sendDropped(List<String> paths) async {
    if (paths.isEmpty) return;
    final l = L10n.of(context);
    final messenger = ScaffoldMessenger.of(context);
    await AppScope.read(context).sendFiles(paths, toChosen: true);
    messenger.showSnackBar(SnackBar(content: Text(l.sentFiles(paths.length))));
  }

  @override
  Widget build(BuildContext context) {
    final platform = AppScope.platformOf(context);
    final content = Column(
      children: [
        const TimelineHeader(),
        _CircleBanner(onAddDevice: widget.onAddDevice),
        const _RelayDownBanner(),
        const _StorageBanner(),
        Expanded(child: _TimelineList(onAddDevice: widget.onAddDevice)),
        const _PreparingBar(),
        const Composer(),
      ],
    );
    return platform.dropTarget(
      onHover: (hovering) => setState(() => _dropHover = hovering),
      onDrop: _sendDropped,
      child: Stack(
        children: [
          content,
          if (_dropHover) const Positioned.fill(child: _DropOverlay()),
        ],
      ),
    );
  }
}

class _DropOverlay extends StatelessWidget {
  const _DropOverlay();

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final l = L10n.of(context);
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
                Text(l.dropToSend, style: context.text.titleMedium),
                const SizedBox(height: 4),
                Text(l.dropToSendHint, style: context.text.bodySmall),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The timeline's title and one short line on the other devices ("2
/// devices online"), like a chat app's header. A tap opens the devices
/// page. Problems are told by the notices under it, not here.
class TimelineHeader extends StatelessWidget {
  const TimelineHeader({super.key});

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final wide = context.isWide;
    final others = app.others;
    final online = others
        .where((m) => m.connection != PeerConnection.offline)
        .length;
    final status = others.isEmpty
        ? l.timelineNoDevices
        : online == 0
        ? l.timelineAllOffline
        : l.timelineOnline(online);

    final statusLine = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        if (others.isNotEmpty) ...[
          Container(
            width: 7,
            height: 7,
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: online > 0 ? c.direct : c.offline,
            ),
          ),
          const SizedBox(width: 6),
        ],
        Flexible(
          child: Text(
            status,
            key: const ValueKey('timeline-status'),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: context.text.bodySmall,
          ),
        ),
      ],
    );

    return Container(
      width: double.infinity,
      decoration: BoxDecoration(
        color: c.fog,
        border: Border(bottom: BorderSide(color: c.line)),
      ),
      child: SafeArea(
        bottom: false,
        child: Semantics(
          button: true,
          child: InkWell(
            key: const ValueKey('timeline-header'),
            onTap: () => AppShell.openDevices(context),
            mouseCursor: fbClickCursor,
            child: Padding(
              padding: EdgeInsets.fromLTRB(
                wide ? 24 : 16,
                wide ? 12 : 8,
                wide ? 24 : 16,
                wide ? 12 : 8,
              ),
              child: Column(
                crossAxisAlignment: wide
                    ? CrossAxisAlignment.start
                    : CrossAxisAlignment.center,
                children: [
                  Text(
                    l.navTimeline,
                    style: wide
                        ? context.text.titleLarge
                        : context.text.titleMedium,
                  ),
                  const SizedBox(height: 2),
                  statusLine,
                ],
              ),
            ),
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

double _sidePadding(BuildContext context, double width) {
  if (!context.isWide) return 12;
  final extra = (width - _contentMaxWidth) / 2;
  return extra > 24 ? extra : 24;
}

sealed class _Row {
  const _Row();
}

class _DayRow extends _Row {
  const _DayRow(this.day);

  final DateTime day;
}

class _ItemRow extends _Row {
  const _ItemRow(this.item, this.showMeta);

  final TimelineItem item;
  final bool showMeta;
}

/// Pictures from one batch shown as one grid.
class _GridRow extends _Row {
  const _GridRow(this.items, this.showMeta);

  final List<FileItem> items;
  final bool showMeta;
}

/// Entries from one device less than this far apart are grouped: one
/// name and time for all of them.
const _groupWindow = Duration(minutes: 5);

/// The rows of the timeline, oldest first: a heading per day, and each
/// entry; pictures of one batch (two or more that can be shown) become one
/// grid, the batch's other files follow it as cards.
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
    if (batch != null && showsAsPicture(item)) {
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
      final pictures = run.where(showsAsPicture).toList();
      if (pictures.length >= 2) {
        rows.add(_GridRow(pictures, startsGroup(item)));
        previous = item;
        for (final other in run.where((f) => !showsAsPicture(f))) {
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
  const _TimelineList({required this.onAddDevice});

  final VoidCallback onAddDevice;

  @override
  State<_TimelineList> createState() => _TimelineListState();
}

class _TimelineListState extends State<_TimelineList> {
  final _scroll = ScrollController();

  /// Scrolled up further than this from the latest entry: new entries are
  /// counted instead of seen.
  static const _awayFrom = 120.0;

  /// The newest entry when last built, to notice new ones.
  ItemId? _latest;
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

  /// New entries at the end: counted while scrolled away; something sent
  /// from here brings the view back to it.
  void _noticeNew(AppController app) {
    final items = app.items;
    final latest = items.isEmpty ? null : items.last.id;
    final before = _latest;
    _latest = latest;
    if (latest == null || before == null || latest == before) return;
    var added = 0;
    for (var i = items.length - 1; i >= 0 && items[i].id != before; i--) {
      added++;
    }
    // The previous newest entry is gone (deleted): nothing to count.
    if (added == items.length) return;
    if (app.isSelf(latest.author)) {
      _unseen = 0;
      WidgetsBinding.instance.addPostFrameCallback((_) => _jumpToLatest());
    } else if (_away) {
      _unseen += added;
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

    if (app.items.isEmpty) {
      return _EmptyTimeline(
        alone: app.others.isEmpty,
        onAddDevice: widget.onAddDevice,
      );
    }

    final rows = _timelineRows(app.items);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final now = DateTime.now();

    final list = LayoutBuilder(
      builder: (context, constraints) {
        final side = _sidePadding(context, constraints.maxWidth);
        return NotificationListener<ScrollNotification>(
          onNotification: (n) {
            // Reversed: "far along" means near the oldest entry.
            if (n.metrics.extentAfter < 400 && app.hasOlder) app.loadOlder();
            return false;
          },
          child: ListView.builder(
            key: const PageStorageKey('timeline'),
            controller: _scroll,
            reverse: true,
            padding: EdgeInsets.fromLTRB(side, 12, side, 16),
            itemCount: rows.length + (app.hasOlder ? 1 : 0),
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

class _EmptyTimeline extends StatelessWidget {
  const _EmptyTimeline({required this.alone, required this.onAddDevice});

  final bool alone;
  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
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
                alone ? l.emptyAloneTitle : l.emptyTitle,
                style: context.text.titleMedium,
                textAlign: TextAlign.center,
              ),
              const SizedBox(height: 8),
              Text(
                alone ? l.emptyAloneBody : l.emptyBody,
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

/// The send box: text, an attach button, and files staged by a paste.
class Composer extends StatefulWidget {
  const Composer({super.key});

  @override
  State<Composer> createState() => _ComposerState();
}

class _ComposerState extends State<Composer> {
  final _text = TextEditingController();
  late final _focus = FocusNode(onKeyEvent: _onKey);
  final List<String> _staged = [];
  final _attachKey = GlobalKey();
  bool _sending = false;

  @override
  void initState() {
    super.initState();
    _text.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _text.dispose();
    _focus.dispose();
    super.dispose();
  }

  /// Computers: Enter sends, Shift+Enter starts a new line.
  ///
  /// The field is multiline with the "new line" action, so the system's
  /// text input inserts the line break for any Enter this lets through
  /// (Windows and macOS only do that for a field with that action; with no
  /// action, Shift+Enter did nothing). A plain Enter is taken here first.
  /// While an input method is composing (pinyin not yet turned into
  /// characters), Enter belongs to it and is let through.
  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (!AppScope.platformOf(context).isDesktop) return KeyEventResult.ignored;
    final key = event.logicalKey;
    if (key != LogicalKeyboardKey.enter &&
        key != LogicalKeyboardKey.numpadEnter) {
      return KeyEventResult.ignored;
    }
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    if (keys.isShiftPressed ||
        keys.isControlPressed ||
        keys.isAltPressed ||
        keys.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    final composing = _text.value.composing;
    if (composing.isValid && !composing.isCollapsed) {
      return KeyEventResult.ignored;
    }
    if (event is KeyDownEvent) _send();
    return KeyEventResult.handled;
  }

  bool get _canSend =>
      !_sending && (_text.text.trim().isNotEmpty || _staged.isNotEmpty);

  /// While this device is leaving nothing new can go out; say so instead of
  /// sending into a group it is about to leave.
  bool _refuseWhileLeaving() {
    if (!AppScope.read(context).leaving) return false;
    ScaffoldMessenger.of(
      context,
    ).showSnackBar(SnackBar(content: Text(L10n.of(context).composerLeaving)));
    return true;
  }

  Future<void> _send() async {
    if (!_canSend || _refuseWhileLeaving()) return;
    final app = AppScope.read(context);
    final text = _text.text.trim();
    final files = [..._staged];
    setState(() {
      _sending = true;
      _text.clear();
      _staged.clear();
    });
    try {
      if (files.isNotEmpty) await app.sendFiles(files, toChosen: true);
      if (text.isNotEmpty) await app.sendText(text);
    } finally {
      if (mounted) setState(() => _sending = false);
      _focus.requestFocus();
    }
  }

  Future<void> _attach() async {
    if (_refuseWhileLeaving()) return;
    final app = AppScope.read(context);
    final platform = AppScope.platformOf(context);
    // Android: ask Photos or Files first, like the native menu on iOS.
    var photos = false;
    if (platform.isAndroid) {
      final l = L10n.of(context);
      final choice = await showModalBottomSheet<bool>(
        context: context,
        builder: (context) => SafeArea(
          child: Column(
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
            ],
          ),
        ),
      );
      if (choice == null) return;
      photos = choice;
    }
    final paths = photos
        ? await platform.pickPhotos()
        : await platform.pickFiles(anchor: _attachButtonRect());
    // Phones hand over copies in the app's own cache (iOS FilePicker.swift,
    // Android file_selector), which the core moves into its storage.
    if (paths.isNotEmpty) {
      await app.sendFiles(
        paths,
        appCopies: !platform.isDesktop,
        toChosen: true,
      );
    }
  }

  /// Where the "+" button is on screen (iOS points its menu at it).
  Rect? _attachButtonRect() {
    final box = _attachKey.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize) return null;
    return box.localToGlobal(Offset.zero) & box.size;
  }

  /// Paste (Command-V on a Mac, Ctrl+V elsewhere): files copied in the
  /// file manager (Finder, Explorer) are staged (a paste is not as
  /// explicit as a drop, so it waits for Send); text goes into the field.
  Future<void> _paste() async {
    final payload = await AppScope.platformOf(context).readClipboard();
    if (!mounted) return;
    if (payload.paths.isNotEmpty) {
      setState(() {
        for (final p in payload.paths) {
          if (!_staged.contains(p)) _staged.add(p);
        }
      });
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
    final platform = AppScope.platformOf(context);
    final wide = context.isWide;
    final desktop = platform.isDesktop;

    final field = TextField(
      controller: _text,
      focusNode: _focus,
      minLines: 1,
      maxLines: 6,
      keyboardType: TextInputType.multiline,
      textInputAction: TextInputAction.newline,
      style: context.text.bodyLarge!.copyWith(fontSize: 15),
      decoration: InputDecoration(
        hintText: l.composerHint,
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
            Padding(
              padding: const EdgeInsets.fromLTRB(8, 6, 4, 2),
              child: Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final path in _staged)
                    _StagedFile(
                      path: path,
                      onRemove: () => setState(() => _staged.remove(path)),
                    ),
                ],
              ),
            ),
          Row(
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              IconButton(
                key: _attachKey,
                tooltip: l.attachFiles,
                onPressed: _attach,
                icon: const Icon(Icons.add_rounded, size: 22),
              ),
              const SizedBox(width: 2),
              Expanded(child: field),
              const SizedBox(width: 6),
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

    return Container(
      color: c.fog,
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
                    children: [const SendToChip(), box],
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _StagedFile extends StatelessWidget {
  const _StagedFile({required this.path, required this.onRemove});

  final String path;
  final VoidCallback onRemove;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final name = path.split(RegExp(r'[\\/]')).last;
    return Container(
      padding: const EdgeInsets.fromLTRB(8, 4, 2, 4),
      decoration: BoxDecoration(
        color: c.fog,
        borderRadius: BorderRadius.circular(FbShape.control),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(fileIconData('', name), size: 15, color: c.inkSoft),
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
          IconButton(
            tooltip: L10n.of(context).removeAttachment,
            onPressed: onRemove,
            icon: const Icon(Icons.close_rounded, size: 14),
            style: IconButton.styleFrom(
              minimumSize: const Size(26, 26),
              padding: EdgeInsets.zero,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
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
/// user: it is being disconnected, it was removed, the others no longer
/// recognise it, or one device's records do not match (a safety warning
/// with a one-step removal).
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
    var warning = false;
    if (app.leaving) {
      text = l.leavingBanner;
      actions = const [];
    } else {
      switch (alert) {
        case null:
          return const SizedBox.shrink();
        case RemovedAlert():
          text = l.removedBanner;
          actions = [
            TextButton(onPressed: onAddDevice, child: Text(l.addDevice)),
            TextButton(onPressed: app.dismissAlert, child: Text(l.gotIt)),
          ];
        case NotRecognizedAlert():
          text = l.notRecognizedBanner;
          actions = [
            TextButton(onPressed: onAddDevice, child: Text(l.addDevice)),
            TextButton(onPressed: app.dismissAlert, child: Text(l.gotIt)),
          ];
        case ForkedAlert(:final member, :final prefix):
          warning = true;
          final name = member?.device.name ?? prefix ?? '?';
          text = l.forkedBanner(name);
          actions = [
            if (member != null)
              TextButton(
                onPressed: () async {
                  await removeDeviceWithFeedback(context, member);
                  app.dismissAlert();
                },
                child: Text(l.forkedRemove(name)),
              ),
            TextButton(onPressed: app.dismissAlert, child: Text(l.gotIt)),
          ];
      }
    }
    return Container(
      key: const ValueKey('circle-banner'),
      margin: const EdgeInsets.fromLTRB(16, 4, 16, 4),
      padding: const EdgeInsets.fromLTRB(14, 10, 8, 4),
      decoration: BoxDecoration(
        color: c.paper,
        borderRadius: BorderRadius.circular(FbShape.control),
        border: Border.all(color: warning ? c.danger : c.inkFaint),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(
                warning
                    ? Icons.warning_amber_rounded
                    : (app.leaving
                          ? Icons.sync_rounded
                          : Icons.link_off_rounded),
                size: 18,
                color: warning ? c.danger : c.inkSoft,
              ),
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
