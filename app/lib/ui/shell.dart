import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import '../backend/backend.dart';
import '../dev/flags.dart';
import '../l10n/gen/l10n.dart';
import '../platform/platform_services.dart';
import '../state/app_controller.dart';
import '../state/notice_batcher.dart';
import '../theme/theme.dart';
import 'devices/add_device.dart';
import 'devices/devices_page.dart';
import 'format.dart';
import 'scope.dart';
import 'settings/connection_settings.dart';
import 'settings/diagnostics_page.dart';
import 'settings/settings_page.dart';
import 'timeline/home_page.dart';
import 'timeline/send_to.dart';
import 'widgets/adaptive.dart';
import 'widgets/platform_icon.dart';

/// The three pages and the navigation around them: a bottom bar on phones, a
/// side rail on wide windows. Also the one place that turns [Notice]s into
/// snackbars, dialogs and system notifications.
class AppShell extends StatefulWidget {
  /// The settings page, in front of whatever page was open (from a file
  /// waiting because of the slow-connection rule, which is there, or from
  /// the storage reminder).
  static void openSettings(BuildContext context) =>
      _shellOf(context)?._showSettings();

  /// The settings page with its advanced settings open on top (from the
  /// notice that the server is out of reach): the connection server is
  /// chosen there.
  static void openAdvancedSettings(BuildContext context) {
    final shell = _shellOf(context);
    if (shell == null) return;
    shell._go(2);
    AdvancedSettingsPage.open(shell.context);
  }

  /// Switches to the devices page (from a conversation's header).
  static void openDevices(BuildContext context) => _shellOf(context)?._go(1);

  /// The devices page with "add a device" open (from the send box when
  /// there is no other device yet).
  static void addDevice(BuildContext context) =>
      _shellOf(context)?._addDevice();

  /// The main page with the conversation [scope] open, in front of
  /// whatever page was open (a device's page, a notification).
  static void openConversation(BuildContext context, Scope scope) =>
      _shellOf(context)?._openConversation(scope);

  const AppShell({super.key, this.initialTab = 0, this.initialOpen});

  final int initialTab;

  /// `diagnostics` or `add`: a page to open on top once the app is ready.
  final String? initialOpen;

  @override
  State<AppShell> createState() => _AppShellState();
}

/// The shell around [context]; from a page pushed on top of it (a device's
/// page), the one shell there is.
_AppShellState? _shellOf(BuildContext context) =>
    context.findAncestorStateOfType<_AppShellState>() ?? _AppShellState._live;

class _AppShellState extends State<AppShell> {
  static _AppShellState? _live;

  @override
  void initState() {
    super.initState();
    _live = this;
  }

  static const _timeline = 0;
  static const _devices = 1;

  /// How long nothing has to move before the platform hears about it.
  static const _transferStopDelay = Duration(seconds: 3);

  late int _index = widget.initialTab;
  bool _initialOpenDone = false;
  bool _unseenArrivals = false;
  StreamSubscription<Notice>? _notices;
  StreamSubscription<SharedPayload>? _shares;
  StreamSubscription<void>? _settingsRequests;
  StreamSubscription<String>? _notificationTaps;
  AppController? _controller;
  PlatformServices? _platform;
  TransferStatus? _lastStatus;
  Timer? _transferStop;
  final _openPairingDialogs = <String>{};

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _platform = AppScope.platformOf(context);
    final controller = AppScope.read(context);
    if (!identical(controller, _controller)) {
      _controller?.removeListener(_syncTransferStatus);
      _notices?.cancel();
      _shares?.cancel();
      _settingsRequests?.cancel();
      _notificationTaps?.cancel();
      _controller = controller;
      controller.addListener(_syncTransferStatus);
      _notices = controller.notices.listen(_onNotice);
      final platform = AppScope.platformOf(context);
      _shares = platform.shares.listen(_onShare);
      _settingsRequests = platform.settingsRequests.listen(
        (_) => _showSettings(),
      );
      _notificationTaps = platform.notificationTaps.listen(_onNotificationTap);
      platform.takeInitialShare().then((share) {
        if (share != null) _onShare(share);
      });
      platform.takeNotificationTap().then((target) {
        if (target != null) _onNotificationTap(target);
      });
    }
    final l = L10n.of(context);
    AppScope.platformOf(context).configureTray(
      showLabel: l.trayShow,
      quitLabel: l.trayQuit,
      // Test-hook builds are the separate app "FerryBeam Dev" (the native
      // runners name the window the same way).
      tooltip: kTestHooks ? 'FerryBeam Dev' : 'FerryBeam',
      settingsLabel: l.menuSettings,
      fileMenuLabel: l.menuFile,
      closeWindowLabel: l.menuCloseWindow,
    );
  }

  @override
  void dispose() {
    if (identical(_live, this)) _live = null;
    _controller?.removeListener(_syncTransferStatus);
    if (_transferStop != null) _reportTransfersStopped();
    _notices?.cancel();
    _shares?.cancel();
    _settingsRequests?.cancel();
    _notificationTaps?.cancel();
    _batcher.dispose();
    super.dispose();
  }

  /// The Mac's "Settings…" (Command-comma): the settings page, in front of
  /// whatever page or dialog was open.
  void _showSettings() {
    if (!mounted) return;
    Navigator.of(context).popUntil((route) => route.isFirst);
    _go(2);
  }

  void _go(int index) => setState(() {
    _index = index;
    if (index == _timeline) _unseenArrivals = false;
  });

  /// A tapped notification. What it carries comes from outside: it only
  /// ever opens a conversation this device has (or "All devices").
  Future<void> _onNotificationTap(String target) async {
    final controller = AppScope.read(context);
    // A tap can launch the app: wait until the node is running.
    await controller.whenReady;
    if (!mounted) return;
    final scope = conversationFromTap(controller, target);
    if (scope != null) _openConversation(scope);
  }

  void _openConversation(Scope scope) {
    if (!mounted) return;
    Navigator.of(context).popUntil((route) => route.isFirst);
    _go(_timeline);
    unawaited(AppScope.read(context).openConversation(scope));
  }

  void _addDevice() {
    _go(_devices);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) showAddDevice(context);
    });
  }

  // ------------------------------------------------------------ incoming

  Future<void> _onShare(SharedPayload share) async {
    if (share.isEmpty || !mounted) return;
    final controller = AppScope.read(context);
    _go(_timeline);
    // A share can launch the app: wait until the node is running.
    await controller.whenReady;
    if (!mounted) return;
    // Another app started this; nothing leaves the device until the user
    // has seen what it is, where it goes, and said yes.
    final sent = await sendFromOutside(
      context,
      share: share,
      // Android copied them into the app's cache (MainActivity.kt), iOS
      // moved them there from the share extension (SharedItems.swift).
      appCopies: true,
      confirm: true,
    );
    if (!sent) _discardShareCopies(share);
  }

  /// Shared files are in the outbox before Dart sees them (Android
  /// `cache/outbox/`, iOS `Library/Caches/outbox/`); a refused share leaves
  /// nothing behind.
  void _discardShareCopies(SharedPayload share) {
    final marker = '${Platform.pathSeparator}outbox${Platform.pathSeparator}';
    for (final path in share.paths) {
      if (!path.contains(marker)) continue;
      try {
        File(path).parent.deleteSync(recursive: true);
      } on FileSystemException {
        // Already gone; the cache is the system's to clear anyway.
      }
    }
  }

  /// The settings for notifications, where the settings page offers them:
  /// "Notify about new messages" on computers (a phone has the system's own
  /// switch), "Show content" on computers and Android (on iPhone the
  /// system's preview setting does this, also for what the notification
  /// service extension shows).
  ({bool notifyMessages, bool showContent}) _notificationSettings() {
    final platform = AppScope.platformOf(context);
    final prefs = AppScope.read(context).uiPrefs;
    return (
      notifyMessages: !platform.isDesktop || prefs.notifyMessages,
      showContent: platform.isIOS || prefs.notificationContent,
    );
  }

  /// New messages and finished downloads are notified together a moment
  /// later, so a burst makes one notification (see [NoticeBatcher]).
  late final _batcher = NoticeBatcher(
    inForeground: () =>
        !mounted || AppScope.platformOf(context).appInForeground,
    showArrivals: _notifyArrivals,
    showDownloads: _notifyDownloads,
  );

  /// One notification per conversation, titled with the device that sent
  /// the newest message; a tap opens that conversation.
  void _notifyArrivals(IncomingNotice notice) {
    if (!mounted) return;
    final settings = _notificationSettings();
    if (!settings.notifyMessages) return;
    final l = L10n.of(context);
    final items = notice.items;
    final sender = notice.senderName;
    AppScope.platformOf(context).notify(
      AppNotification(
        id: notificationIdFor(notice.scope),
        title: sender.isEmpty ? 'FerryBeam' : sender,
        body: switch (items.last) {
          _ when !settings.showContent && items.length == 1 =>
            l.notifyNewMessage,
          TextItem(:final text) when items.length == 1 => text,
          final FileItem file when items.length == 1 => file.displayName,
          _ => l.notifyItems(items.length),
        },
        target: notice.scope.key,
      ),
    );
  }

  /// Finished downloads that no arrival notification covered: one
  /// notification for all of them.
  void _notifyDownloads(List<FileItem> files) {
    if (!mounted) return;
    final settings = _notificationSettings();
    if (!settings.notifyMessages) return;
    final l = L10n.of(context);
    final file = files.first;
    AppScope.platformOf(context).notify(
      AppNotification(
        id: 2,
        title: l.notifySaved,
        body: files.length > 1
            ? l.transferCount(files.length)
            // Without content: the device it came from, not the name.
            : settings.showContent
            ? file.displayName
            : (file.authorName.isEmpty ? 'FerryBeam' : file.authorName),
      ),
    );
  }

  void _onNotice(Notice notice) {
    if (!mounted) return;
    final l = L10n.of(context);
    final platform = AppScope.platformOf(context);
    final background = !platform.appInForeground;

    switch (notice) {
      case IncomingNotice():
        if (_index != _timeline) setState(() => _unseenArrivals = true);
        if (background && _notificationSettings().notifyMessages) {
          _batcher.add(notice);
        }
      case DownloadedNotice():
        if (background && _notificationSettings().notifyMessages) {
          _batcher.add(notice);
        }
      case PairingNotice(:final request):
        if (background) {
          platform.notify(
            AppNotification(
              id: 4,
              title: l.pairRequestTitle(request.device.name),
              body: l.pairRequestBody,
              important: true,
            ),
          );
        }
        _showPairingDialog(request);
      case PairedNotice(:final name):
        if (background) {
          platform.notify(
            AppNotification(id: 5, title: 'FerryBeam', body: l.pairAdded(name)),
          );
        }
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            key: const ValueKey('paired-snackbar'),
            content: Text(l.pairAdded(name)),
          ),
        );
      case ErrorNotice(:final code, :final message):
        showErrorSnackBar(context, code, message);
    }
  }

  void _showPairingDialog(PairingRequest request) {
    if (!_openPairingDialogs.add(request.requestId)) return;
    // AppScope sits above the navigator, so the dialog can read it directly.
    showFbDialog<void>(
      context: context,
      builder: (dialogContext) {
        // Close by itself once the request is answered from anywhere.
        final pending = AppScope.of(dialogContext).pairingRequests
            .any((r) => r.requestId == request.requestId);
        if (!pending) {
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (dialogContext.mounted &&
                _openPairingDialogs.remove(request.requestId)) {
              Navigator.of(dialogContext).pop();
            }
          });
        }
        return PairingRequestDialog(request: request);
      },
    ).whenComplete(() => _openPairingDialogs.remove(request.requestId));
  }

  /// Mirrors active transfers into the Android foreground service, and on
  /// iOS into how long the app asks to keep running in the background.
  /// The end is reported a moment late, so several sends in a row are one
  /// start and one stop.
  void _syncTransferStatus() {
    final controller = _controller;
    if (controller == null || !mounted) return;
    final platform = AppScope.platformOf(context);
    if (!platform.isAndroid && !platform.isIOS) return;
    final l = L10n.of(context);
    final active = controller.activeTransfers;
    final sending = controller.uploads.values.toList();
    final preparing = controller.preparing.values.toList();
    TransferStatus? status;
    if (active.isEmpty && preparing.isNotEmpty) {
      // Hashing a large file before it can be offered: the process has to
      // survive this too, or the send is lost half-way.
      final total = preparing.fold<int>(0, (sum, p) => sum + p.bytesTotal);
      final done = preparing.fold<int>(0, (sum, p) => sum + p.bytesDone);
      status = TransferStatus(
        title: l.preparingTitle,
        text: formatProgressBytes(done, total),
        progress: total == 0 ? null : done / total,
      );
    } else if (active.isEmpty && sending.isNotEmpty) {
      // Only uploads: another device is downloading from this one. The
      // process must stay alive until it has everything.
      final total = sending.fold<int>(0, (sum, u) => sum + u.total);
      final sent = sending.fold<int>(0, (sum, u) => sum + u.bytesSent);
      status = TransferStatus(
        title: l.uploadCount(sending.length),
        text: formatProgressBytes(sent, total),
        progress: total == 0 ? null : sent / total,
      );
    } else if (active.isNotEmpty) {
      final moving = active
          .where((f) => f.state == FileState.transferring)
          .toList();
      final total = active.fold<int>(0, (sum, f) => sum + f.size);
      final received = active.fold<int>(0, (sum, f) => sum + f.received);
      status = TransferStatus(
        title: active.length == 1
            ? active.first.displayName
            : l.transferCount(active.length),
        text: moving.isEmpty
            ? l.transferWaiting
            : formatProgressBytes(received, total),
        progress: moving.isEmpty || total == 0 ? null : received / total,
      );
    }
    final last = _lastStatus;
    if (status == null) {
      if (last != null) {
        _transferStop ??= Timer(_transferStopDelay, _reportTransfersStopped);
      }
      return;
    }
    _transferStop?.cancel();
    _transferStop = null;
    final same =
        last != null &&
        last.title == status.title &&
        ((last.progress ?? -1) * 100).floor() ==
            ((status.progress ?? -1) * 100).floor();
    if (same) return;
    _lastStatus = status;
    platform.setTransferStatus(status);
  }

  void _reportTransfersStopped() {
    _transferStop?.cancel();
    _transferStop = null;
    _lastStatus = null;
    _platform?.setTransferStatus(null);
  }

  // ---------------------------------------------------------------- build

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final c = context.fb;

    if (!app.ready) {
      final error = app.startError;
      return Scaffold(
        body: Center(
          child: error != null
              ? _StartFailed(
                  error: error,
                  // Only these may offer to clear the data directory.
                  // macOS and iOS: identity_key_mismatch (the keychain's
                  // key no longer opens the identity, e.g. after the user
                  // reset the keychain, or on a new iPhone) offers it as
                  // "start over as a new device"; the key can only come
                  // from FerryBeam's own keychain item (KeyVault.swift),
                  // so this is safe.
                  // keychain_unavailable never does: the keychain itself
                  // is unusable and clearing would not help.
                  recoverable:
                      app.startErrorCode == 'storage' ||
                      app.startErrorCode == 'key_protector' ||
                      app.startErrorCode == 'identity_key_mismatch',
                  asNewDevice: app.startErrorCode == 'identity_key_mismatch',
                  explanation: switch (app.startErrorCode) {
                    'keychain_unavailable' =>
                      AppScope.platformOf(context).isIOS
                          ? L10n.of(context).startFailedKeychainPhone
                          : L10n.of(context).startFailedKeychain,
                    'identity_key_mismatch' =>
                      AppScope.platformOf(context).isIOS
                          ? L10n.of(context).startFailedIdentityKeyPhone
                          : L10n.of(context).startFailedIdentityKey,
                    _ => null,
                  },
                )
              : FbSpinner(size: 22, color: c.inkSoft),
        ),
      );
    }

    if (!_initialOpenDone) {
      _initialOpenDone = true;
      final open = widget.initialOpen;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        if (open == 'diagnostics') {
          Navigator.of(context).push(
            MaterialPageRoute<void>(builder: (_) => const DiagnosticsPage()),
          );
        } else if (open == 'add') {
          _addDevice();
        }
      });
    }

    final pages = IndexedStack(
      index: _index,
      children: [
        HomePage(onAddDevice: _addDevice, active: _index == _timeline),
        const DevicesPage(),
        const SettingsPage(),
      ],
    );

    final destinations = [
      _Destination(
        l.navMessages,
        Icons.forum_outlined,
        Icons.forum,
        badge: _unseenArrivals,
      ),
      _Destination(
        l.navDevices,
        Icons.devices_outlined,
        Icons.devices,
        badge: app.pairingRequests.isNotEmpty,
      ),
      _Destination(
        l.navSettings,
        Icons.tune_outlined,
        Icons.tune,
        // A newer version whose banner is still up.
        badge: app.updates?.bannerVisible ?? false,
      ),
    ];

    if (context.isWide) {
      return Scaffold(
        body: Row(
          children: [
            _SideRail(destinations: destinations, index: _index, onSelect: _go),
            VerticalDivider(width: 1, color: c.line),
            Expanded(child: pages),
          ],
        ),
      );
    }
    // A conversation opened from the list has the whole screen, like a
    // chat app's; back returns to the list and its bar.
    final inConversation =
        _index == _timeline && app.listMode && app.openScope != null;
    return Scaffold(
      body: pages,
      bottomNavigationBar: inConversation
          ? null
          : DecoratedBox(
              decoration: BoxDecoration(
                border: Border(top: BorderSide(color: c.line)),
              ),
              child: NavigationBar(
                selectedIndex: _index,
                onDestinationSelected: _go,
                destinations: [
                  for (final (i, d) in destinations.indexed)
                    NavigationDestination(
                      icon: _Badged(
                        show: d.badge,
                        index: i,
                        child: Icon(d.icon),
                      ),
                      selectedIcon: _Badged(
                        show: d.badge,
                        index: i,
                        child: Icon(d.selectedIcon),
                      ),
                      label: d.label,
                    ),
                ],
              ),
            ),
    );
  }
}

class _Destination {
  const _Destination(
    this.label,
    this.icon,
    this.selectedIcon, {
    this.badge = false,
  });

  final String label;
  final IconData icon;
  final IconData selectedIcon;
  final bool badge;
}

class _Badged extends StatelessWidget {
  const _Badged({required this.show, required this.index, required this.child});

  final bool show;

  /// The destination's place; the dot's key is `nav-badge-<index>`.
  final int index;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    if (!show) return child;
    return Stack(
      clipBehavior: Clip.none,
      children: [
        child,
        Positioned(
          right: -3,
          top: -2,
          child: Container(
            key: ValueKey('nav-badge-$index'),
            width: 8,
            height: 8,
            decoration: BoxDecoration(
              color: context.fb.ink,
              shape: BoxShape.circle,
              border: Border.all(color: context.fb.paper, width: 1.5),
            ),
          ),
        ),
      ],
    );
  }
}

class _SideRail extends StatelessWidget {
  const _SideRail({
    required this.destinations,
    required this.index,
    required this.onSelect,
  });

  final List<_Destination> destinations;
  final int index;
  final ValueChanged<int> onSelect;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final l = L10n.of(context);
    final self = AppScope.of(context).self;
    return SizedBox(
      width: 196,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(10, 14, 10, 12),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(10, 2, 8, 18),
              child: Text(
                'FerryBeam',
                style: FbType.style(
                  17,
                  weight: 700,
                  spacing: -0.2,
                  color: c.ink,
                ),
              ),
            ),
            for (final (i, d) in destinations.indexed)
              Padding(
                padding: const EdgeInsets.only(bottom: 2),
                child: _RailItem(
                  destination: d,
                  index: i,
                  selected: i == index,
                  onTap: () => onSelect(i),
                ),
              ),
            const Spacer(),
            if (self != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(10, 0, 8, 2),
                child: Row(
                  children: [
                    PlatformIcon(self.platform, size: 15),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            self.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: context.text.labelMedium,
                          ),
                          Text(l.thisDevice, style: context.text.labelSmall),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _RailItem extends StatelessWidget {
  const _RailItem({
    required this.destination,
    required this.index,
    required this.selected,
    required this.onTap,
  });

  final _Destination destination;
  final int index;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Semantics(
      button: true,
      selected: selected,
      child: Material(
        color: selected ? c.paper : Colors.transparent,
        borderRadius: BorderRadius.circular(FbShape.control),
        child: InkWell(
          onTap: onTap,
          mouseCursor: fbClickCursor,
          borderRadius: BorderRadius.circular(FbShape.control),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 9),
            child: Row(
              children: [
                _Badged(
                  show: destination.badge,
                  index: index,
                  child: Icon(
                    selected ? destination.selectedIcon : destination.icon,
                    size: 19,
                    color: selected ? c.ink : c.inkSoft,
                  ),
                ),
                const SizedBox(width: 12),
                Text(
                  destination.label,
                  style: context.text.labelLarge!.copyWith(
                    color: selected ? c.ink : c.inkSoft,
                    fontWeight: selected ? FontWeight.w600 : FontWeight.w500,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The conversation a notification's [target] names, if it is one
/// [controller] knows: "All devices", the one conversation of a device with
/// at most one other device, or a device that is a member or has a
/// conversation here. Anything else (malformed, or made up by someone else)
/// is null.
Scope? conversationFromTap(AppController controller, String target) {
  if (target.length > 80) return null;
  final scope = Scope.parse(target);
  if (scope == null) return null;
  if (scope.isAllDevices || scope.isEverything) return scope;
  final id = scope.deviceId!;
  if (!RegExp(r'^[0-9a-f]{64}$').hasMatch(id)) return null;
  final known =
      controller.deviceOf(id) != null ||
      controller.conversations.any((c) => c.scope == scope);
  return known ? scope : null;
}

/// Notifications of one conversation replace each other; different
/// conversations get their own.
int notificationIdFor(Scope scope) => scope.isAllDevices || scope.isEverything
    ? 10
    : 11 + (scope.deviceId.hashCode & 0xffff);

/// The node could not start. For a data directory it cannot open (a database
/// this build cannot read, or damage) it offers to clear it and start over.
class _StartFailed extends StatefulWidget {
  const _StartFailed({
    required this.error,
    required this.recoverable,
    this.asNewDevice = false,
    this.explanation,
  });

  final String error;
  final bool recoverable;

  /// Word the reset as "start over as a new device" (the identity itself is
  /// lost, not just damaged data).
  final bool asNewDevice;

  /// What happened and what to do, in the user's words, when known.
  final String? explanation;

  @override
  State<_StartFailed> createState() => _StartFailedState();
}

class _StartFailedState extends State<_StartFailed> {
  bool _busy = false;
  bool _details = false;

  Future<void> _reset() async {
    final l = L10n.of(context);
    final controller = AppScope.read(context);
    final ok = await showFbDialog<bool>(
      context: context,
      builder: (context) => FbAlertDialog(
        title: Text(
          widget.asNewDevice ? l.resetAsNewDeviceTitle : l.resetDataTitle,
        ),
        // The same on every platform: received files are deleted along
        // with everything else in the data directory, and that is final.
        content: Text(
          widget.asNewDevice ? l.resetAsNewDeviceBody : l.resetDataBody,
        ),
        actions: [
          FbDialogAction(
            label: l.cancel,
            onPressed: () => Navigator.of(context).pop(false),
          ),
          FbDialogAction(
            key: const ValueKey('reset-confirm'),
            label: widget.asNewDevice ? l.resetAsNewDeviceConfirm : l.clear,
            primary: true,
            destructive: true,
            onPressed: () => Navigator.of(context).pop(true),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    setState(() => _busy = true);
    try {
      await controller.resetDataAndRestart();
    } catch (_) {
      // init() recorded the new error; the shell shows it.
    }
    if (mounted) setState(() => _busy = false);
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    return Padding(
      padding: const EdgeInsets.all(24),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 520),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              widget.recoverable && !widget.asNewDevice
                  ? l.startFailedStorage
                  : l.startFailed,
              textAlign: TextAlign.center,
              style: context.text.titleSmall,
            ),
            if (widget.explanation != null) ...[
              const SizedBox(height: 8),
              Text(
                widget.explanation!,
                textAlign: TextAlign.center,
                style: context.text.bodyMedium,
              ),
            ],
            const SizedBox(height: 8),
            // The raw error is for troubleshooting, one tap away.
            if (_details)
              SelectableText(
                widget.error,
                textAlign: TextAlign.center,
                style: context.text.bodySmall,
              )
            else
              TextButton(
                onPressed: () => setState(() => _details = true),
                child: Text(l.errDetails),
              ),
            if (widget.recoverable) ...[
              const SizedBox(height: 20),
              FilledButton(
                onPressed: _busy ? null : _reset,
                child: Text(
                  !widget.asNewDevice
                      ? l.resetData
                      : AppScope.platformOf(context).isIOS
                      ? l.resetAsNewDevicePhone
                      : l.resetAsNewDevice,
                ),
              ),
            ],
          ],
        ),
      ),
    );
  }
}
