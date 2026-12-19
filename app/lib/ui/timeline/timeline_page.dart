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
    await AppScope.read(context).sendFiles(paths);
    messenger.showSnackBar(SnackBar(content: Text(l.sentFiles(paths.length))));
  }

  @override
  Widget build(BuildContext context) {
    final platform = AppScope.platformOf(context);
    final content = Column(
      children: [
        DeviceStrip(onAddDevice: widget.onAddDevice),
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

/// The other devices and how each is reachable right now. Always on screen
/// above the timeline.
class DeviceStrip extends StatelessWidget {
  const DeviceStrip({super.key, required this.onAddDevice});

  final VoidCallback onAddDevice;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final wide = context.isWide;
    final others = [...app.others]
      ..sort((a, b) => b.connection.index.compareTo(a.connection.index));

    final Widget devices;
    if (others.isEmpty) {
      devices = Row(
        children: [
          Expanded(
            child: Text(
              l.noOtherDevices,
              style: context.text.bodySmall,
              maxLines: 2,
            ),
          ),
          const SizedBox(width: 12),
          OutlinedButton(onPressed: onAddDevice, child: Text(l.addDevice)),
        ],
      );
    } else {
      devices = SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        reverse: wide,
        child: Row(
          children: [
            for (final (i, member) in others.indexed) ...[
              if (i > 0) const SizedBox(width: 8),
              DeviceChip(member: member),
            ],
          ],
        ),
      );
    }

    return Container(
      decoration: BoxDecoration(
        color: c.fog,
        border: Border(bottom: BorderSide(color: c.line)),
      ),
      child: SafeArea(
        bottom: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(wide ? 24 : 12, 10, wide ? 24 : 12, 10),
          child: wide
              ? Row(
                  children: [
                    Text(l.navTimeline, style: context.text.titleLarge),
                    const SizedBox(width: 24),
                    Expanded(
                      child: others.isEmpty
                          ? devices
                          : Align(
                              alignment: Alignment.centerRight,
                              child: devices,
                            ),
                    ),
                  ],
                )
              : devices,
        ),
      ),
    );
  }
}

class DeviceChip extends StatelessWidget {
  const DeviceChip({super.key, required this.member});

  final Member member;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final l = L10n.of(context);
    final offline = member.connection == PeerConnection.offline;
    return Semantics(
      label: '${member.device.name}, ${routeLabel(l, member.connection)}',
      excludeSemantics: true,
      child: Container(
        height: 34,
        padding: const EdgeInsets.symmetric(horizontal: 10),
        decoration: BoxDecoration(
          color: offline ? Colors.transparent : c.paper,
          borderRadius: BorderRadius.circular(17),
          border: Border.all(color: offline ? c.line : c.paper),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            PlatformIcon(
              member.device.platform,
              size: 15,
              color: offline ? c.inkFaint : c.inkSoft,
            ),
            const SizedBox(width: 6),
            ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 140),
              child: Text(
                member.device.name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: context.text.labelMedium!.copyWith(
                  color: offline ? c.inkSoft : c.ink,
                ),
              ),
            ),
            const SizedBox(width: 10),
            RouteBadge(member.connection, dense: true),
          ],
        ),
      ),
    );
  }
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

class _TimelineList extends StatelessWidget {
  const _TimelineList({required this.onAddDevice});

  final VoidCallback onAddDevice;

  /// Entries from one device less than this far apart share a heading.
  static const _groupWindow = Duration(minutes: 4);

  List<_Row> _rows(List<TimelineItem> items) {
    final rows = <_Row>[];
    TimelineItem? previous;
    for (final item in items) {
      final t = item.timestamp;
      final newDay =
          previous == null ||
          previous.timestamp.year != t.year ||
          previous.timestamp.month != t.month ||
          previous.timestamp.day != t.day;
      if (newDay) rows.add(_DayRow(t));
      final sameGroup =
          !newDay &&
          previous.id.author == item.id.author &&
          t.difference(previous.timestamp).abs() < _groupWindow;
      rows.add(_ItemRow(item, !sameGroup));
      previous = item;
    }
    return rows;
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final wide = context.isWide;

    if (app.items.isEmpty) {
      return _EmptyTimeline(
        alone: app.others.isEmpty,
        onAddDevice: onAddDevice,
      );
    }

    final rows = _rows(app.items);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final now = DateTime.now();
    final horizontal = wide ? 24.0 : 12.0;

    return NotificationListener<ScrollNotification>(
      onNotification: (n) {
        // The list is reversed, so "far along" means near the oldest entry.
        if (n.metrics.extentAfter < 400 && app.hasOlder) app.loadOlder();
        return false;
      },
      child: ListView.builder(
        key: const PageStorageKey('timeline'),
        reverse: true,
        padding: EdgeInsets.fromLTRB(horizontal, 12, horizontal, 16),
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
            _ItemRow(:final item, :final showMeta) => TimelineEntry(
              key: ValueKey(item.id),
              item: item,
              showMeta: showMeta,
            ),
          };
        },
      ),
    );
  }
}

class _DayHeading extends StatelessWidget {
  const _DayHeading({required this.text});

  final String text;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Padding(
      padding: EdgeInsets.only(
        top: 22,
        bottom: 2,
        left: context.isWide ? 148 : 2,
      ),
      child: Row(
        children: [
          Text(
            text,
            style: context.text.labelMedium!.copyWith(color: c.inkSoft),
          ),
          const SizedBox(width: 12),
          Expanded(child: Divider(color: c.line)),
        ],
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
      if (files.isNotEmpty) await app.sendFiles(files);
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
        : await platform.pickFiles();
    // Phones hand over copies in the app's own cache (iOS FilePicker.swift,
    // Android file_selector), which the core moves into its storage.
    if (paths.isNotEmpty) {
      await app.sendFiles(paths, appCopies: !platform.isDesktop);
    }
  }

  /// Paste: files copied in the file manager are staged (a paste is not as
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
        hintText: desktop ? l.composerHintDesktop : l.composerHint,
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
            wide ? 24 + 148 : 12,
            4,
            wide ? 24 : 12,
            wide ? 16 : 10,
          ),
          child: Align(
            alignment: Alignment.centerLeft,
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth: wide ? 620 : double.infinity,
              ),
              child: Focus(
                onFocusChange: (_) => setState(() {}),
                child: CallbackShortcuts(
                  bindings: {
                    // Enter and Shift+Enter: _onKey.
                    if (desktop) ...{
                      const SingleActivator(
                        LogicalKeyboardKey.keyV,
                        control: true,
                      ): _paste,
                    },
                  },
                  child: box,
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
              onPressed: () => AppShell.openSettings(context),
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
