import 'dart:async';

import 'package:flutter/widgets.dart';

/// Text and files handed to the app from outside: the share sheet (Android,
/// and the iOS share extension), or the clipboard.
class SharedPayload {
  const SharedPayload({this.text, this.paths = const [], this.copies = false});

  final String? text;

  /// Absolute paths the backend can read.
  final List<String> paths;

  /// The [paths] are copies the app made and owns, e.g. a picture pasted
  /// from the clipboard: sending hands them over
  /// (`AppController.sendFiles(appCopies: true)`), dropping them deletes
  /// them ([PlatformServices.discardCopies]).
  final bool copies;

  bool get isEmpty => (text == null || text!.trim().isEmpty) && paths.isEmpty;
}

/// A system notification.
class AppNotification {
  const AppNotification({
    required this.id,
    required this.title,
    required this.body,
    this.important = false,
    this.target,
  });

  /// Notifications with the same id replace each other.
  final int id;
  final String title;
  final String body;

  /// Needs the user's answer (pairing request, relay question).
  final bool important;

  /// What a tap on it opens: a conversation's `Scope.key`. Comes back
  /// through [PlatformServices.notificationTaps].
  final String? target;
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

/// A finished file in FerryBeam's own storage, as handed to the system to
/// preview, open, save or drag out. [path] must be a completed file inside
/// that storage (never a `.fbpart`); the native side checks it again
/// against the root given to [PlatformServices.setFilesRoot]. The one
/// exception is [own].
@immutable
class LocalFile {
  const LocalFile({
    required this.path,
    required this.name,
    required this.mime,
    required this.size,
    this.own = false,
  });

  /// A file this computer sent, where the user keeps it: outside
  /// FerryBeam's storage, so the native side skips that check. Only for
  /// [PlatformServices.preview] and [PlatformServices.openWith]; it is
  /// never saved, dragged out or deleted.
  final bool own;

  final String path;

  /// The name the user knows the file by (suggested when saving).
  final String name;
  final String mime;
  final int size;
}

/// How handing a file to the system went.
enum OpenResult {
  /// Shown or opened.
  opened,

  /// No preview and no app for this kind of file: offer "open with".
  noApp,

  /// Refused or failed (outside FerryBeam's storage, gone, system error).
  failed,

  /// Windows: opening it would run something (the system's dangerous-type
  /// check or FerryBeam's list, `windows/runner/file_safety.cpp`). Not
  /// opened; the UI explains and offers "Show in folder".
  dangerous,
}

/// Where a phone saved a file.
enum SavedTo { photos, files }

/// What the user did with a phone's save sheet.
@immutable
class PhoneSave {
  const PhoneSave(this.savedTo);

  /// Null when the user cancelled.
  final SavedTo? savedTo;

  bool get saved => savedTo != null;
}

/// How this copy of FerryBeam gets a newer version
/// ([PlatformServices.updateMode]).
enum UpdateMode {
  /// Google Play updates it, or there are no updates for this platform: no
  /// checks and nothing on screen.
  none,

  /// Windows, installed with FerryBeam's installer: the app downloads the
  /// new installer and runs it ([PlatformServices.installUpdate]); the
  /// installer closes FerryBeam, replaces it and opens it again.
  install,

  /// Android, installed from the APK: the app downloads the new APK and
  /// hands it to the system's package installer
  /// ([PlatformServices.installUpdate]). The system asks the user, who may
  /// say no; FerryBeam stays as it is until then, and an update closes it
  /// without opening it again.
  systemInstall,

  /// macOS, a copy that can replace itself (not running from the disk
  /// image or from where it was downloaded): Sparkle installs the new
  /// version in place and opens it again ([PlatformServices.updateApp]),
  /// with its own windows. When Sparkle finds nothing or fails, the package
  /// opens in the browser as in [UpdateMode.download].
  sparkle,

  /// Any other Mac copy, the Windows portable zip, and Linux: the new
  /// package opens in the browser ([PlatformServices.openUrl]).
  download,

  /// iOS: the App Store updates the app; the app only says that a newer
  /// version is there and opens its App Store page
  /// ([PlatformServices.openUrl]).
  store,
}

/// How a hand-over to Sparkle ([PlatformServices.updateApp]) ended.
enum AppUpdaterOutcome {
  /// The cycle ended normally: the user postponed or skipped the update, or
  /// it will be installed when FerryBeam quits. (After an installation
  /// FerryBeam is replaced and opened again, and nothing answers.)
  finished,

  /// The user cancelled the installation, or postponed the authorization
  /// it needed.
  cancelled,

  /// Sparkle's feed has no newer version.
  notFound,

  /// Anything else: the feed or the package could not be read or verified,
  /// the installation failed, or Sparkle could not start.
  failed,
}

/// Everything the UI needs from the host platform that is not the backend.
///
/// The widgets depend on this interface only; tests use
/// [NoopPlatformServices], the app uses `RealPlatformServices`.
abstract class PlatformServices {
  /// Desktop window with mouse, keyboard, tray and drag-and-drop (Windows,
  /// macOS, Linux).
  bool get isDesktop;
  bool get isAndroid;
  bool get isIOS;

  /// A Mac (also [isDesktop]). Wording differs: FerryBeam waits in the
  /// menu bar there, in the tray on Windows and Linux.
  bool get isMacOS;

  /// The device has a camera the scanner can use.
  bool get canScan;

  Future<void> init();

  /// Shares that arrive while the app runs (Android share sheet, iOS share
  /// extension).
  Stream<SharedPayload> get shares;

  /// The share that launched the app, if any. Returns it once.
  Future<SharedPayload?> takeInitialShare();

  /// Files to send, from the system's file picker. Phones answer copies in
  /// the outbox, which the app owns (handed over when sent, deleted with
  /// [discardCopies] when not).
  Future<List<String>> pickFiles();

  /// Phones: the system photo picker (images and videos), copied into the
  /// outbox. Computers return nothing.
  Future<List<String>> pickPhotos();

  /// [preparePhotos] can convert photos on this device (phones). Where it
  /// is false the "+" menu offers no "send as originals" switch.
  bool get canPreparePhotos;

  /// Converts picked photos into a widely usable, smaller form before
  /// sending. A picture whose short edge is over 1536 px is scaled down to
  /// that short edge. HEIC / HEIF always becomes JPEG; a JPEG is re-encoded
  /// only when it is scaled; a PNG without a transparent pixel becomes
  /// JPEG (not an animated one). A converted JPEG or PNG is used only when
  /// it is smaller in bytes than the source. Orientation is applied to the
  /// pixels, colours end up in sRGB, and GPS tags are dropped. Anything
  /// else, and anything that fails to convert, stays as it is. Answers one
  /// path per input, in the same order: the input itself, or the converted
  /// file that replaced it (next to it in the outbox; the original is
  /// deleted). Only files in the outbox are touched. Platforms that cannot
  /// convert return [paths].
  Future<List<String>> preparePhotos(List<String> paths);
  Future<String?> pickDirectory();

  /// Clipboard contents. Computers, in this order: files copied in the file
  /// manager; text that is not blank (copying cells in a spreadsheet puts
  /// a picture of them there too); a picture (a screenshot, "Copy image"),
  /// written to a new PNG file the app owns ([SharedPayload.copies]). A
  /// picture that cannot be read counts as none. Phones: text.
  Future<SharedPayload> readClipboard();

  /// Deletes copies the app made ([SharedPayload.copies]: a pasted picture,
  /// a phone's picked files) that will not be sent after all. Best effort;
  /// never touches anything else.
  Future<void> discardCopies(List<String> paths);

  Future<void> copyText(String text);

  /// Puts the picture at [path] on the clipboard as a picture, for pasting
  /// into another app. Android hands over the file itself (a `content://`
  /// address from FerryBeam's file provider, so [path] must be a received
  /// or sent file); elsewhere the picture is decoded here and copied as PNG
  /// (plus TIFF on macOS and a bitmap on Windows), so the caller must have
  /// checked that it is safe to decode. Answers whether it worked.
  Future<bool> copyImage(String path);

  Future<bool> requestNotificationPermission();
  Future<void> notify(AppNotification notification);

  /// The [AppNotification.target] of a notification the user tapped. It
  /// comes from outside Dart: only use it to pick a conversation the app
  /// knows.
  Stream<String> get notificationTaps;

  /// The tap that launched the app (Android, macOS, iOS), if any. Returns
  /// it once.
  Future<String?> takeNotificationTap();

  /// Whether this device has any network at all (an address on some
  /// interface other than loopback / link-local). False means pairing
  /// cannot work: there is no path to another device.
  Future<bool> hasNetwork();

  /// Whether the app window is visible and focused; notifications are only
  /// worth showing when it is not.
  bool get appInForeground;

  /// Shows the file in the system file manager (desktop).
  Future<void> reveal(String path);

  // Received files (all platforms) ------------------------------------------

  /// Tells the native side where FerryBeam keeps received files; preview,
  /// open, save and drag-out refuse any path outside it. Only the first
  /// call counts.
  Future<void> setFilesRoot(String root);

  /// Shows the file with the system's viewer: Quick Look on iOS and macOS,
  /// the default app on Android (`ACTION_VIEW`, read access to this one
  /// file only), Windows and Linux.
  Future<OpenResult> preview(LocalFile file);

  /// Lets the user pick another app for the file: the share sheet on iOS,
  /// a chooser on Android, an app picker on macOS, "Open with" on Windows,
  /// the system's app chooser dialog on Linux.
  Future<OpenResult> openWith(LocalFile file);

  /// Phones: images and videos go to the photo library, anything else
  /// through the system's "Save to Files" sheet (or the share sheet).
  Future<PhoneSave> saveToPhone(LocalFile file);

  /// Computers: the system "Save as" dialog, starting in Downloads. Returns
  /// the chosen path or null when cancelled.
  Future<String?> pickSaveLocation(String suggestedName);

  /// Computers: copies [source] to [destination], keeping extended
  /// attributes (on macOS the quarantine mark the core put on a received
  /// file; on Windows the copy is marked "from the Internet",
  /// `Zone.Identifier`), replacing what the user agreed to replace in the
  /// dialog. A destination that cannot hold the mark (FAT32 / exFAT on
  /// Windows) still counts as saved; that is only logged.
  Future<void> copyOut(String source, String destination);

  /// Files can be dragged out of the window to the desktop or a folder
  /// (Windows and macOS).
  bool get canDragOut;

  /// Starts dragging [file] out of the window; call while the mouse button
  /// is down. Completes with true once a copy was made somewhere.
  Future<bool> dragOut(LocalFile file);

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

  /// Ends the app for real (on Windows, and on Linux with a tray, closing
  /// the window only hides it).
  Future<void> quit();

  /// Tray menu wording and tooltip (the menu itself is native). On a Mac
  /// also the wording of the menu items FerryBeam adds: "Settings…"
  /// (Command-comma) in the app menu, and a File menu with "Close Window"
  /// (Command-W).
  Future<void> configureTray({
    required String showLabel,
    required String quitLabel,
    required String tooltip,
    String? settingsLabel,
    String? fileMenuLabel,
    String? closeWindowLabel,
  });

  /// macOS: "Settings…" was chosen in the app menu (or Command-comma).
  Stream<void> get settingsRequests;

  /// Desktop: the window was just hidden while the app keeps running (the
  /// close button with the tray icon on Windows and Linux, closing the
  /// window on a Mac). Whatever was on screen is no longer in front of the
  /// user.
  Stream<void> get windowHidden;

  // Android and iOS ---------------------------------------------------------

  /// Android: starts, updates or (with null) stops the transfer foreground
  /// service. iOS: whether files are moving, which decides how long the app
  /// keeps running after it goes to the background.
  Future<void> setTransferStatus(TransferStatus? status);

  // iOS ---------------------------------------------------------------------

  /// Registers with APNs (no question to the user) and answers this app's
  /// device token; null when there is none (no network, simulator without
  /// push, not iOS).
  Future<ApnsToken?> apnsToken();

  /// Hands the notification service extension what it needs to say who
  /// sent what: this device's id, the key that opens envelopes for it and
  /// the names of the other devices. Stored in the keychain shared with
  /// the extension.
  Future<void> setNotificationKeys(NotificationKeys keys);

  // Android -----------------------------------------------------------------

  /// Holds the Wi-Fi multicast lock mDNS discovery needs.
  Future<void> setMulticastLock(bool held);

  // Updates -----------------------------------------------------------------

  /// How this copy of FerryBeam is updated: [UpdateMode.install] on Windows
  /// when the installer's `unins000.exe` is next to the program,
  /// [UpdateMode.sparkle] on a Mac whose copy can replace itself (the native
  /// side's `canSelfUpdate`), [UpdateMode.store] on iOS, [UpdateMode.none]
  /// for an Android app installed from Google Play,
  /// [UpdateMode.systemInstall] for any other Android app, otherwise
  /// [UpdateMode.download].
  Future<UpdateMode> updateMode();

  /// Linux: how this copy was installed, the first line of the file
  /// `package` next to the program (`deb`, `rpm` or `tar`, written by
  /// `tool/package_linux.sh`; `readLinuxPackage`), or '' without one. Null
  /// on every other platform. The update check asks for the matching
  /// package (`UpdateController`).
  String? get linuxPackage;

  /// Opens [url] in the default browser; on iOS only App Store pages
  /// (`https://apps.apple.com/...`), which open in the App Store. Only
  /// `https` addresses; anything else is refused (throws [ArgumentError]).
  Future<void> openUrl(String url);

  /// Opens a web address found in a message ([findLinks]) the way the
  /// system opens one: in the default browser, or on a phone in the app
  /// that takes that address. Only `http` and `https` addresses
  /// ([isWebUrl]); anything else is refused (throws [ArgumentError]).
  Future<void> openLink(String url);

  /// Starts installing the verified package at [installerPath] and returns;
  /// throws when it could not be started.
  ///
  /// * Windows ([UpdateMode.install]): runs the installer silently; it
  ///   closes FerryBeam, installs, and opens it again.
  /// * Android ([UpdateMode.systemInstall]): hands the APK to the system's
  ///   package installer (`MainActivity.kt`, `installUpdate`), which asks
  ///   the user. [installerPath] must be a file directly inside the update
  ///   folder the native side named (`NativeNodeEnvironment.updateDir`);
  ///   anything else is refused.
  Future<void> installUpdate(String installerPath);

  /// macOS ([UpdateMode.sparkle]): hands the update to Sparkle
  /// (`macos/Runner/AppUpdater.swift`), which looks for it in its feed,
  /// shows its own windows, installs it in place and opens FerryBeam again.
  /// Completes when Sparkle's cycle ends; never when it quit the app to
  /// install. A call while one runs brings Sparkle's window forward and
  /// completes with the same outcome. [feedUrl]: test builds only, the feed
  /// to read instead of the one in `Info.plist`.
  Future<AppUpdaterOutcome> updateApp({String? feedUrl});
}

/// [url] is an absolute `https` address with a host.
bool isHttpsUrl(String url) {
  final uri = Uri.tryParse(url);
  return uri != null &&
      uri.scheme == 'https' &&
      uri.host.isNotEmpty &&
      uri.userInfo.isEmpty;
}

/// [url] is an absolute `http` or `https` address with a host.
bool isWebUrl(String url) {
  final uri = Uri.tryParse(url);
  return uri != null &&
      (uri.scheme == 'http' || uri.scheme == 'https') &&
      uri.host.isNotEmpty &&
      uri.userInfo.isEmpty;
}

/// An APNs device token with what the server needs to use it.
class ApnsToken {
  const ApnsToken({
    required this.token,
    required this.sandbox,
    required this.topic,
  });

  /// Hex.
  final String token;

  /// The build talks to APNs' development environment
  /// (`aps-environment = development`).
  final bool sandbox;

  /// The app's bundle identifier.
  final String topic;

  /// The core's provider name.
  String get provider => sandbox ? 'apns-sandbox' : 'apns';
}

/// See [PlatformServices.setNotificationKeys].
class NotificationKeys {
  const NotificationKeys({
    required this.me,
    required this.openKey,
    required this.names,
  });

  /// This device's id (hex).
  final String me;

  /// `envelope_open_key`, 32 bytes.
  final List<int> openKey;

  /// Device id (hex) → name, for every other member.
  final Map<String, String> names;
}

/// Does nothing and reports a plain phone. For widget tests.
class NoopPlatformServices implements PlatformServices {
  NoopPlatformServices({
    this.isDesktop = false,
    this.isAndroid = false,
    this.isIOS = false,
    this.isMacOS = false,
    this.canScan = false,
    this.linuxPackage,
  });

  @override
  final bool isDesktop;
  @override
  final bool isAndroid;
  @override
  final bool isIOS;
  @override
  final bool isMacOS;

  /// Feed this to act as the Mac's "Settings…" menu item.
  final settingsRequestController = StreamController<void>.broadcast();

  @override
  Stream<void> get settingsRequests => settingsRequestController.stream;

  /// Feed this to act as the window being hidden to the tray.
  final windowHiddenController = StreamController<void>.broadcast();

  @override
  Stream<void> get windowHidden => windowHiddenController.stream;

  /// The last labels passed to [configureTray].
  Map<String, String?> trayLabels = const {};
  @override
  final bool canScan;

  final shareController = StreamController<SharedPayload>.broadcast();
  final List<AppNotification> notifications = [];

  /// Feed this to act as a tap on a notification.
  final notificationTapController = StreamController<String>.broadcast();

  @override
  Stream<String> get notificationTaps => notificationTapController.stream;

  /// What [takeNotificationTap] returns (once).
  String? initialNotificationTap;

  @override
  Future<String?> takeNotificationTap() async {
    final tap = initialNotificationTap;
    initialNotificationTap = null;
    return tap;
  }

  /// What [hasNetwork] answers.
  bool network = true;

  @override
  Future<bool> hasNetwork() async => network;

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
  Future<List<String>> pickPhotos() async => filesToPick;

  /// What [canPreparePhotos] answers.
  bool photoPreparing = false;

  @override
  bool get canPreparePhotos => photoPreparing;

  /// Every list passed to [preparePhotos].
  final List<List<String>> preparedPhotos = [];

  /// What [preparePhotos] answers for a path; paths not in it come back
  /// unchanged.
  Map<String, String> preparedPaths = const {};

  @override
  Future<List<String>> preparePhotos(List<String> paths) async {
    preparedPhotos.add([...paths]);
    return [for (final p in paths) preparedPaths[p] ?? p];
  }

  @override
  Future<String?> pickDirectory() async => directoryToPick;

  @override
  Future<SharedPayload> readClipboard() async => clipboard;

  /// Every list passed to [discardCopies].
  final List<List<String>> discarded = [];

  @override
  Future<void> discardCopies(List<String> paths) async =>
      discarded.add([...paths]);

  @override
  Future<void> copyText(String text) async => copied = text;

  /// Paths passed to [copyImage], and what it answers.
  final List<String> copiedImages = [];
  bool copyImageResult = true;

  @override
  Future<bool> copyImage(String path) async {
    copiedImages.add(path);
    return copyImageResult;
  }

  /// How many times [requestNotificationPermission] was called.
  int notificationPermissionRequests = 0;

  @override
  Future<bool> requestNotificationPermission() async {
    notificationPermissionRequests++;
    return true;
  }

  @override
  Future<void> notify(AppNotification notification) async =>
      notifications.add(notification);

  @override
  bool get appInForeground => foreground;

  /// Paths passed to [reveal].
  final List<String> revealed = [];

  @override
  Future<void> reveal(String path) async => revealed.add(path);

  /// Set by [dropTarget]; tests call them to simulate files dragged over
  /// the window and dropped.
  ValueChanged<bool>? simulateHover;
  ValueChanged<List<String>>? simulateDrop;

  @override
  Widget dropTarget({
    required Widget child,
    required ValueChanged<bool> onHover,
    required ValueChanged<List<String>> onDrop,
  }) {
    simulateHover = onHover;
    simulateDrop = onDrop;
    return child;
  }

  String? filesRoot;
  final List<String> previewed = [];
  LocalFile? lastPreviewed;
  final List<String> openedWith = [];
  final List<String> savedToPhone = [];
  final List<(String, String)> copiedOut = [];
  OpenResult previewResult = OpenResult.opened;
  OpenResult openWithResult = OpenResult.opened;
  PhoneSave phoneSaveResult = const PhoneSave(SavedTo.files);
  String? saveLocation;
  bool dragOutResult = false;

  @override
  Future<void> setFilesRoot(String root) async => filesRoot ??= root;

  @override
  Future<OpenResult> preview(LocalFile file) async {
    previewed.add(file.path);
    lastPreviewed = file;
    return previewResult;
  }

  @override
  Future<OpenResult> openWith(LocalFile file) async {
    openedWith.add(file.path);
    return openWithResult;
  }

  @override
  Future<PhoneSave> saveToPhone(LocalFile file) async {
    savedToPhone.add(file.path);
    return phoneSaveResult;
  }

  /// Names offered in "Save as" dialogs.
  final List<String> suggestedNames = [];

  @override
  Future<String?> pickSaveLocation(String suggestedName) async {
    suggestedNames.add(suggestedName);
    return saveLocation;
  }

  @override
  Future<void> copyOut(String source, String destination) async =>
      copiedOut.add((source, destination));

  @override
  bool get canDragOut => isDesktop;

  @override
  Future<bool> dragOut(LocalFile file) async => dragOutResult;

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
    String? settingsLabel,
    String? fileMenuLabel,
    String? closeWindowLabel,
  }) async => trayLabels = {
    'show': showLabel,
    'quit': quitLabel,
    'tooltip': tooltip,
    'settings': settingsLabel,
    'fileMenu': fileMenuLabel,
    'closeWindow': closeWindowLabel,
  };

  @override
  Future<void> setTransferStatus(TransferStatus? status) async =>
      transferStatuses.add(status);

  @override
  Future<void> setMulticastLock(bool held) async => multicastLock = held;

  /// What [apnsToken] answers.
  ApnsToken? apns;

  /// Every value passed to [setNotificationKeys].
  final List<NotificationKeys> notificationKeys = [];

  @override
  Future<ApnsToken?> apnsToken() async => apns;

  @override
  Future<void> setNotificationKeys(NotificationKeys keys) async =>
      notificationKeys.add(keys);

  /// What [updateMode] answers.
  UpdateMode updateModeAnswer = UpdateMode.none;

  @override
  final String? linuxPackage;

  /// Every address passed to [openUrl], to [openLink], and the installers
  /// passed to [installUpdate].
  final List<String> openedUrls = [];
  final List<String> openedLinks = [];
  final List<String> installedUpdates = [];

  /// Thrown by [installUpdate] when set.
  Object? installError;

  /// The feed addresses passed to [updateApp], one per call.
  final List<String?> appUpdates = [];

  /// What [updateApp] answers, after [appUpdateGate] when that is set;
  /// [appUpdateError] is thrown instead when set.
  AppUpdaterOutcome appUpdateOutcome = AppUpdaterOutcome.finished;
  Completer<void>? appUpdateGate;
  Object? appUpdateError;

  @override
  Future<UpdateMode> updateMode() async => updateModeAnswer;

  @override
  Future<void> openUrl(String url) async {
    if (!isHttpsUrl(url)) throw ArgumentError.value(url, 'url', 'not https');
    openedUrls.add(url);
  }

  /// Thrown by [openLink] when set.
  Object? openLinkError;

  @override
  Future<void> openLink(String url) async {
    if (!isWebUrl(url)) {
      throw ArgumentError.value(url, 'url', 'not a web address');
    }
    if (openLinkError != null) throw openLinkError!;
    openedLinks.add(url);
  }

  @override
  Future<void> installUpdate(String installerPath) async {
    final error = installError;
    if (error != null) throw error;
    installedUpdates.add(installerPath);
  }

  @override
  Future<AppUpdaterOutcome> updateApp({String? feedUrl}) async {
    appUpdates.add(feedUrl);
    final gate = appUpdateGate;
    if (gate != null) await gate.future;
    final error = appUpdateError;
    if (error != null) throw error;
    return appUpdateOutcome;
  }
}
