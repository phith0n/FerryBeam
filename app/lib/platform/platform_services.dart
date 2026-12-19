import 'dart:async';

import 'package:flutter/widgets.dart';

/// Text and files handed to the app from outside: the Android share sheet,
/// or the clipboard.
class SharedPayload {
  const SharedPayload({this.text, this.paths = const []});

  final String? text;

  /// Absolute paths the backend can read.
  final List<String> paths;

  bool get isEmpty => (text == null || text!.trim().isEmpty) && paths.isEmpty;
}

/// A system notification.
class AppNotification {
  const AppNotification({
    required this.id,
    required this.title,
    required this.body,
    this.important = false,
  });

  /// Notifications with the same id replace each other.
  final int id;
  final String title;
  final String body;

  /// Needs the user's answer (pairing request, relay question).
  final bool important;
}

/// What the Android foreground service shows while files move.
class TransferStatus {
  const TransferStatus({
    required this.title,
    required this.text,
    required this.progress,
  });

  final String title;
  final String text;

  /// 0..1, or null for "waiting".
  final double? progress;
}

/// Everything the UI needs from the host platform that is not the backend.
///
/// The widgets depend on this interface only; tests use
/// [NoopPlatformServices], the app uses `RealPlatformServices`.
abstract class PlatformServices {
  /// Desktop window with mouse, keyboard, tray and drag-and-drop.
  bool get isDesktop;
  bool get isAndroid;
  bool get isIOS;

  /// The device has a camera the scanner can use.
  bool get canScan;

  Future<void> init();

  /// Shares that arrive while the app runs (Android share sheet).
  Stream<SharedPayload> get shares;

  /// The share that launched the app, if any. Returns it once.
  Future<SharedPayload?> takeInitialShare();

  Future<List<String>> pickFiles();
  Future<String?> pickDirectory();

  /// Clipboard contents: text, or files copied in the file manager.
  Future<SharedPayload> readClipboard();
  Future<void> copyText(String text);

  Future<bool> requestNotificationPermission();
  Future<void> notify(AppNotification notification);

  /// Whether the app window is visible and focused; notifications are only
  /// worth showing when it is not.
  bool get appInForeground;

  /// Shows the file in the system file manager (desktop).
  Future<void> reveal(String path);

  /// Wraps [child] so files dragged onto it are reported. Platforms without
  /// drag-and-drop return [child] unchanged.
  Widget dropTarget({
    required Widget child,
    required ValueChanged<bool> onHover,
    required ValueChanged<List<String>> onDrop,
  });

  // Windows -----------------------------------------------------------------

  Future<bool> autostartEnabled();
  Future<void> setAutostart(bool enabled);

  /// Ends the app for real (on Windows, closing the window only hides it).
  Future<void> quit();

  /// Tray menu wording and tooltip (the menu itself is native).
  Future<void> configureTray({
    required String showLabel,
    required String quitLabel,
    required String tooltip,
  });

  // Android and iOS ---------------------------------------------------------

  /// Android: starts, updates or (with null) stops the transfer foreground
  /// service. iOS: whether files are moving, which decides how long the app
  /// keeps running after it goes to the background.
  Future<void> setTransferStatus(TransferStatus? status);

  // Android -----------------------------------------------------------------

  /// Holds the Wi-Fi multicast lock mDNS discovery needs.
  Future<void> setMulticastLock(bool held);
}

/// Does nothing and reports a plain phone. For widget tests.
class NoopPlatformServices implements PlatformServices {
  NoopPlatformServices({
    this.isDesktop = false,
    this.isAndroid = false,
    this.isIOS = false,
    this.canScan = false,
  });

  @override
  final bool isDesktop;
  @override
  final bool isAndroid;
  @override
  final bool isIOS;
  @override
  final bool canScan;

  final shareController = StreamController<SharedPayload>.broadcast();
  final List<AppNotification> notifications = [];
  final List<TransferStatus?> transferStatuses = [];
  List<String> filesToPick = const [];
  String? directoryToPick;
  SharedPayload clipboard = const SharedPayload();
  String? copied;
  bool autostart = false;
  bool multicastLock = false;
  bool foreground = true;

  @override
  Future<void> init() async {}

  @override
  Stream<SharedPayload> get shares => shareController.stream;

  @override
  Future<SharedPayload?> takeInitialShare() async => null;

  @override
  Future<List<String>> pickFiles() async => filesToPick;

  @override
  Future<String?> pickDirectory() async => directoryToPick;

  @override
  Future<SharedPayload> readClipboard() async => clipboard;

  @override
  Future<void> copyText(String text) async => copied = text;

  @override
  Future<bool> requestNotificationPermission() async => true;

  @override
  Future<void> notify(AppNotification notification) async =>
      notifications.add(notification);

  @override
  bool get appInForeground => foreground;

  @override
  Future<void> reveal(String path) async {}

  /// Set by [dropTarget]; tests call it to simulate a drop.
  ValueChanged<List<String>>? simulateDrop;

  @override
  Widget dropTarget({
    required Widget child,
    required ValueChanged<bool> onHover,
    required ValueChanged<List<String>> onDrop,
  }) {
    simulateDrop = onDrop;
    return child;
  }

  @override
  Future<bool> autostartEnabled() async => autostart;

  @override
  Future<void> setAutostart(bool enabled) async => autostart = enabled;

  @override
  Future<void> quit() async {}

  @override
  Future<void> configureTray({
    required String showLabel,
    required String quitLabel,
    required String tooltip,
  }) async {}

  @override
  Future<void> setTransferStatus(TransferStatus? status) async =>
      transferStatuses.add(status);

  @override
  Future<void> setMulticastLock(bool held) async => multicastLock = held;
}
