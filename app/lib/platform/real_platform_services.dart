import 'dart:async';
import 'dart:io';
import 'dart:isolate';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:pasteboard/pasteboard.dart';

import '../dev/flags.dart';
import '../ui/files/file_kind.dart';
import 'app_log.dart';
import 'clipboard_image.dart';
import 'platform_services.dart';

/// [PlatformServices] for the real Windows, macOS, Linux, Android and iOS
/// apps.
///
/// Three small method channels reach code that lives in this repository
/// (`app.ferrybeam/desktop`: `windows/runner/desktop_integration.cpp`,
/// `macos/Runner/DesktopIntegration.swift` and the Linux runner in
/// `linux/runner/`; `app.ferrybeam/android`:
/// `android/.../MainActivity.kt`; `app.ferrybeam/ios`:
/// `ios/Runner/PhoneIntegration.swift`); the rest goes through plugins. See
/// docs/development/app.md ("Dependencies") for why each was chosen.
class RealPlatformServices implements PlatformServices {
  static const _desktop = MethodChannel('app.ferrybeam/desktop');
  static const _android = MethodChannel('app.ferrybeam/android');
  static const _ios = MethodChannel('app.ferrybeam/ios');

  final _shares = StreamController<SharedPayload>.broadcast();
  final _settingsRequests = StreamController<void>.broadcast();
  final _notificationTaps = StreamController<String>.broadcast();

  /// Sent by the Windows runner (a click on the tray balloon,
  /// `desktop_integration.cpp`), the Linux runner (the default action of
  /// one of FerryBeam's desktop notifications), Android (`MainActivity.kt`,
  /// only for a PendingIntent carrying FerryBeam's own token), and the
  /// notification center delegates on macOS (`DesktopIntegration.swift`) and
  /// iOS (`AppDelegate.swift` / `PhoneIntegration.swift`).
  @override
  Stream<String> get notificationTaps => _notificationTaps.stream;

  /// Android, macOS and iOS keep the tap that launched the app until this
  /// asks for it; from then on taps are pushed as `notificationTapped`.
  @override
  Future<bool> hasNetwork() async {
    try {
      final interfaces = await NetworkInterface.list(
        includeLoopback: false,
        includeLinkLocal: false,
      );
      return interfaces.any((i) => i.addresses.isNotEmpty);
    } on Object {
      // Not knowing is not a reason to stop the user.
      return true;
    }
  }

  @override
  Future<String?> takeNotificationTap() async {
    final channel = Platform.isAndroid
        ? _android
        : Platform.isIOS
        ? _ios
        : Platform.isMacOS
        ? _desktop
        : null;
    if (channel == null) return null;
    try {
      return await channel.invokeMethod<String>('takeNotificationTap');
    } on PlatformException {
      return null;
    }
  }

  void _onNotificationTapped(Object? arguments) {
    final target = arguments is Map ? arguments['target'] : null;
    if (target is String && target.isNotEmpty && target.length <= 80) {
      _notificationTaps.add(target);
    }
  }

  @override
  Stream<void> get settingsRequests => _settingsRequests.stream;

  final _windowHidden = StreamController<void>.broadcast();

  @override
  Stream<void> get windowHidden => _windowHidden.stream;

  @override
  bool get isMacOS => Platform.isMacOS;

  @override
  bool get isDesktop => _desktopOs;

  static bool get _desktopOs =>
      Platform.isWindows || Platform.isMacOS || Platform.isLinux;

  @override
  bool get isAndroid => Platform.isAndroid;

  @override
  bool get isIOS => Platform.isIOS;

  @override
  bool get canScan => Platform.isAndroid || Platform.isIOS;

  @override
  Future<void> init() async {
    if (_desktopOs) {
      // The app menu's "Settings…" (DesktopIntegration.swift).
      _desktop.setMethodCallHandler((call) async {
        if (call.method == 'openSettings') _settingsRequests.add(null);
        // The close button with the tray icon (desktop_integration.cpp,
        // the Linux runner) and a closed window on a Mac
        // (MainFlutterWindow.swift).
        if (call.method == 'windowHidden') _windowHidden.add(null);
        if (call.method == 'notificationTapped') {
          _onNotificationTapped(call.arguments);
        }
      });
    }
    if (Platform.isAndroid) {
      _android.setMethodCallHandler((call) async {
        if (call.method == 'onShare') {
          final share = _decodeShare(call.arguments);
          if (share != null) _shares.add(share);
        }
        if (call.method == 'notificationTapped') {
          _onNotificationTapped(call.arguments);
        }
      });
    }
    if (Platform.isIOS) {
      _ios.setMethodCallHandler((call) async {
        // The share extension (ios/ShareExtension), taken over by
        // ios/Runner/SharedItems.swift when FerryBeam comes to the front.
        if (call.method == 'onShare') {
          final share = _decodeShare(call.arguments);
          if (share != null) _shares.add(share);
        }
        if (call.method == 'notificationTapped') {
          _onNotificationTapped(call.arguments);
        }
      });
    }
  }

  SharedPayload? _decodeShare(Object? raw) {
    if (raw is! Map) return null;
    final share = SharedPayload(
      text: raw['text'] as String?,
      paths: [...?(raw['paths'] as List?)?.cast<String>()],
    );
    return share.isEmpty ? null : share;
  }

  @override
  Stream<SharedPayload> get shares => _shares.stream;

  /// Android: the share that launched the app. iOS: whatever the share
  /// extension left while FerryBeam was not listening yet.
  @override
  Future<SharedPayload?> takeInitialShare() async {
    final channel = Platform.isAndroid
        ? _android
        : Platform.isIOS
        ? _ios
        : null;
    if (channel == null) return null;
    return _decodeShare(
      await channel.invokeMethod<Object?>('takeInitialShare'),
    );
  }

  /// Launch arguments: `main`'s args on Windows, macOS and Linux (the macOS
  /// and Linux runners pass their command line on), the `fb_args` intent
  /// extra on Android, the process arguments on iOS (`xcrun devicectl
  /// device process launch ... app.ferrybeam.dev ARGS`; Flutter does not
  /// pass them to `main` there).
  ///
  /// Android and iOS have no product use for launch options, so without test
  /// hooks they are never read (Kotlin refuses the extra as well; on iOS the
  /// Swift side exists only in the `dev` flavor).
  Future<List<String>> launchArgs(List<String> mainArgs) async {
    if (Platform.isIOS) {
      if (!kTestHooks) return const [];
      final raw = await _ios.invokeMapMethod<String, Object?>('launchArgs');
      final args = [...?(raw?['args'] as List?)?.cast<String>()];
      final resolved = iosTestPaths(args, raw?['home'] as String? ?? '');
      debugPrint('FerryBeam: launch arguments $resolved');
      return resolved;
    }
    if (!Platform.isAndroid) return mainArgs;
    if (!kTestHooks) return const [];
    final extra = await _android.invokeMethod<String>('launchArgs');
    if (extra == null || extra.trim().isEmpty) return mainArgs;
    return extra.trim().split(RegExp(r'\s+'));
  }

  /// The installed Android package (`app.ferrybeam`, or `app.ferrybeam.dev`
  /// for builds with test hooks).
  Future<String?> androidPackageName() =>
      _android.invokeMethod<String>('packageName');

  /// Android, macOS and iOS: where the node lives, the device name, and the
  /// key-encryption key, unwrapped from the Android Keystore (`KeyVault.kt`)
  /// or read from the keychain (`macos/Runner/KeyVault.swift`,
  /// `ios/Runner/KeyVault.swift`). See `rust/src/keys.rs`.
  Future<NativeNodeEnvironment> nativeNodeEnvironment() async {
    final channel = Platform.isAndroid
        ? _android
        : Platform.isIOS
        ? _ios
        : _desktop;
    final raw = await channel.invokeMapMethod<String, Object?>(
      'nodeEnvironment',
    );
    if (raw == null) {
      throw StateError('nodeEnvironment returned nothing');
    }
    final keychainError = raw['keychainError'] as String?;
    if (keychainError != null) {
      debugPrint('FerryBeam: no key-encryption key: $keychainError');
    }
    _outboxDir = raw['outboxDir'] as String?;
    return NativeNodeEnvironment(
      dataDir: raw['dataDir']! as String,
      deviceName:
          raw['deviceName'] as String? ??
          (Platform.isAndroid
              ? 'Android'
              : Platform.isIOS
              ? 'iPhone'
              : Platform.localHostname),
      keyEncryptionKey: raw['keyEncryptionKey'] as Uint8List?,
      outboxDir: raw['outboxDir'] as String?,
      updateDir: raw['updateDir'] as String?,
    );
  }

  /// macOS: single instance. A second FerryBeam hands over to the first and
  /// exits (returns false). [separateNode] (a `--data-dir` test instance,
  /// only in builds with test hooks) runs alongside. Elsewhere: true (the
  /// Windows and Linux runners keep to one instance before Dart starts).
  Future<bool> claimInstance({required bool separateNode}) async {
    if (!Platform.isMacOS) return true;
    return await _desktop.invokeMethod<bool>('claimInstance', {
          'separate': separateNode,
        }) ??
        true;
  }

  /// Phones: copies of shared and picked files (`lib/state/outbox.dart`).
  String? _outboxDir;

  /// The native side's channel on a phone.
  MethodChannel? get _phone => Platform.isAndroid
      ? _android
      : Platform.isIOS
      ? _ios
      : null;

  /// The system photo picker; the native side copies what was picked into
  /// the outbox (`MainActivity.kt`, `ios/Runner/FilePicker.swift`).
  @override
  Future<List<String>> pickPhotos() async {
    final channel = _phone;
    if (channel == null) return const [];
    return await channel.invokeListMethod<String>('pickPhotos') ?? const [];
  }

  @override
  bool get canPreparePhotos => _phone != null;

  /// Android: `PhotoPreparer.kt`; iOS: `PhotoPreparer` in `FilePicker.swift`.
  /// One photo at a time, off the main thread. Preparing never stops a
  /// send: if the channel fails, the photos go as picked.
  @override
  Future<List<String>> preparePhotos(List<String> paths) async {
    final channel = _phone;
    if (channel == null || paths.isEmpty) return paths;
    try {
      final prepared = await channel.invokeListMethod<String>('preparePhotos', {
        'paths': paths,
      });
      if (prepared == null || prepared.length != paths.length) {
        AppLog.warn('photos not prepared: unexpected answer');
        return paths;
      }
      return prepared;
    } on PlatformException catch (e) {
      AppLog.warn('photos not prepared: ${e.code}');
      return paths;
    } on MissingPluginException {
      AppLog.warn('photos not prepared: not implemented');
      return paths;
    }
  }

  /// iOS: the document picker, copied into the outbox
  /// (`ios/Runner/FilePicker.swift`). Android: file_selector copies each
  /// picked file to `cache/<uuid>/<name>`; it is moved on into the outbox,
  /// where share-sheet copies already are, so one set of cleanup rules
  /// covers both. Computers: the files where they are.
  @override
  Future<List<String>> pickFiles() async {
    if (Platform.isIOS) {
      return await _ios.invokeListMethod<String>('pickFiles') ?? const [];
    }
    final files = await openFiles();
    final paths = [for (final f in files) f.path];
    final outbox = _outboxDir;
    if (!Platform.isAndroid || outbox == null) return paths;
    return [for (final p in paths) await _intoOutbox(p, outbox)];
  }

  /// Moves a picked file to `<outbox>/<n>/<name>` (same volume: a rename)
  /// and drops file_selector's then-empty folder. On failure the file stays
  /// where it is and is sent from there.
  static Future<String> _intoOutbox(String path, String outbox) async {
    final file = File(path);
    final name = path.substring(path.lastIndexOf('/') + 1);
    try {
      Directory folder;
      var n = DateTime.now().microsecondsSinceEpoch;
      do {
        folder = Directory('$outbox/p${n++}');
      } while (await folder.exists());
      await folder.create(recursive: true);
      final moved = await file.rename('${folder.path}/$name');
      try {
        await file.parent.delete(); // only if empty
      } on FileSystemException {
        // Something else is in there; leave it.
      }
      return moved.path;
    } on FileSystemException catch (e) {
      debugPrint('FerryBeam: picked file stays in place: ${e.message}');
      return path;
    }
  }

  @override
  Future<String?> pickDirectory() => getDirectoryPath();

  @override
  Future<SharedPayload> readClipboard() async {
    if (_desktopOs) {
      final files = await Pasteboard.files();
      if (files.isNotEmpty) return SharedPayload(paths: files);
    }
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    final text = data?.text;
    if (_desktopOs && (text == null || text.trim().isEmpty)) {
      final picture = await _pastedPicture();
      if (picture != null) return SharedPayload(paths: [picture], copies: true);
    }
    return SharedPayload(text: text);
  }

  /// The clipboard's picture as a new PNG file in [pasteDirectory], or null
  /// when there is none or it cannot be read. On Windows the runner's
  /// `clipboardPng` (the "PNG" clipboard format, transparency kept) comes
  /// first. `Pasteboard.image` answers PNG on macOS and Linux (GTK's pixbuf
  /// saved as PNG) and the bytes of a `.bmp` file made from CF_DIB on
  /// Windows, which is converted off the UI thread into an opaque PNG.
  static Future<String?> _pastedPicture() async {
    try {
      final bytes = await _windowsClipboardPng() ?? await Pasteboard.image;
      if (bytes == null || bytes.isEmpty) return null;
      final png = isPng(bytes)
          ? bytes
          : await Isolate.run(() => pngFromBmp(bytes));
      if (png == null) {
        AppLog.warn('clipboard picture not pasted: unknown format');
        return null;
      }
      return await writePastedPicture(
        png,
        root: pasteDirectory(),
        now: DateTime.now(),
      );
    } on Object catch (e) {
      AppLog.warn('clipboard picture not pasted: ${e.runtimeType}');
      return null;
    }
  }

  /// The clipboard's "PNG" format as the Windows runner reads it, or null
  /// off Windows, when it is absent or not PNG, or when the runner cannot
  /// answer; the caller then falls back to `Pasteboard.image`.
  static Future<Uint8List?> _windowsClipboardPng() async {
    if (!Platform.isWindows) return null;
    try {
      final bytes = await _desktop.invokeMethod<Uint8List>('clipboardPng');
      return bytes != null && isPng(bytes) ? bytes : null;
    } on MissingPluginException {
      return null;
    } on PlatformException catch (e) {
      AppLog.warn('clipboard PNG not read: ${e.code}');
      return null;
    }
  }

  /// Only the folder of each copy is deleted: on a computer a pasted
  /// picture's in [pasteDirectory], on a phone a picked file's in the outbox
  /// (`<outbox>/<n>/<name>`, `lib/state/outbox.dart`); see [pasteFolderOf].
  /// Any other path is left alone.
  @override
  Future<void> discardCopies(List<String> paths) async {
    final root = _phone != null ? _outboxDir : pasteDirectory();
    if (root == null) return;
    for (final path in paths) {
      final folder = pasteFolderOf(path, root);
      if (folder == null) continue;
      try {
        await Directory(folder).delete(recursive: true);
      } on FileSystemException {
        // Already gone, or in use; the next start sweeps it.
      }
    }
  }

  @override
  Future<void> copyText(String text) =>
      Clipboard.setData(ClipboardData(text: text));

  /// Android: `ReceivedFiles.copyImage` puts a `content://` address of the
  /// file on the clipboard (the system lets the app that pastes read it).
  /// iOS, macOS, Windows, Linux: decoded here and handed over as PNG; the
  /// native side adds TIFF (macOS) or uses the bitmap made here (Windows,
  /// the only platform that gets one).
  @override
  Future<bool> copyImage(String path) async {
    if (Platform.isAndroid) {
      return await _android.invokeMethod<bool>('copyImage', {'path': path}) ??
          false;
    }
    final channel = Platform.isIOS ? _ios : (_desktopOs ? _desktop : null);
    if (channel == null) return false;
    final image = await encodeForClipboard(path, windows: Platform.isWindows);
    return await channel.invokeMethod<bool>('copyImage', {
          'png': image.png,
          'dib': ?image.dib,
        }) ??
        false;
  }

  @override
  Future<bool> requestNotificationPermission() async {
    if (Platform.isIOS) {
      return await _ios.invokeMethod<bool>('requestNotificationPermission') ??
          false;
    }
    if (!Platform.isAndroid) return true;
    return await _android.invokeMethod<bool>('requestNotificationPermission') ??
        false;
  }

  /// Shown natively: a notification on the `arrivals` or `actions` channel
  /// on Android, a toast through the tray icon on Windows, a desktop
  /// notification over D-Bus on Linux (none when the desktop has no
  /// notification server), a user notification on macOS and iOS
  /// (permission is asked the first time).
  @override
  Future<void> notify(AppNotification notification) async {
    final args = {
      'id': notification.id,
      'title': notification.title,
      'body': notification.body,
      'important': notification.important,
      'target': ?notification.target,
    };
    try {
      if (Platform.isAndroid) {
        await _android.invokeMethod<void>('notify', args);
      } else if (Platform.isIOS) {
        await _ios.invokeMethod<void>('notify', args);
      } else if (_desktopOs) {
        await _desktop.invokeMethod<void>('notify', args);
      }
    } on PlatformException catch (e) {
      debugPrint('notification not shown: ${e.message}');
      AppLog.warn('notification not shown: ${e.code}');
    }
  }

  @override
  bool get appInForeground =>
      WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed;

  /// Linux: the runner asks the file manager over D-Bus
  /// (`org.freedesktop.FileManager1`) and opens the folder when none
  /// answers; no file name goes through a command line there.
  @override
  Future<void> reveal(String path) async {
    if (Platform.isWindows) {
      await Process.start('explorer.exe', ['/select,', path]);
    } else if (Platform.isMacOS) {
      await Process.start('/usr/bin/open', ['-R', path]);
    } else if (Platform.isLinux) {
      await _desktop.invokeMethod<bool>('reveal', {'path': path});
    }
  }

  // ------------------------------------------------------- received files

  /// The channel that owns file handling on this platform.
  MethodChannel? get _files => Platform.isAndroid
      ? _android
      : Platform.isIOS
      ? _ios
      : _desktopOs
      ? _desktop
      : null;

  Map<String, Object?> _fileArgs(LocalFile file) => {
    'path': file.path,
    'name': file.name,
    'mime': file.mime,
    'own': file.own,
    'kind': isImageFile(file.name, file.mime)
        ? 'image'
        : isVideoFile(file.name, file.mime)
        ? 'video'
        : 'file',
  };

  static OpenResult _openResult(String? raw) => switch (raw) {
    // A cancelled app picker is not a failure worth a message.
    'opened' || 'cancelled' => OpenResult.opened,
    'noApp' => OpenResult.noApp,
    'dangerous' => OpenResult.dangerous,
    _ => OpenResult.failed,
  };

  @override
  Future<void> setFilesRoot(String root) async {
    await _files?.invokeMethod<void>('setFilesRoot', {'root': root});
  }

  @override
  Future<OpenResult> preview(LocalFile file) async {
    final channel = _files;
    if (channel == null) return OpenResult.failed;
    return _openResult(
      await channel.invokeMethod<String>('previewFile', _fileArgs(file)),
    );
  }

  @override
  Future<OpenResult> openWith(LocalFile file) async {
    final channel = _files;
    if (channel == null) return OpenResult.failed;
    final language =
        WidgetsBinding.instance.platformDispatcher.locale.languageCode;
    return _openResult(
      await channel.invokeMethod<String>('openWith', {
        ..._fileArgs(file),
        // macOS: the last entry of the app menu.
        'other': switch (language) {
          'zh' => '其他…',
          'ja' => 'その他…',
          _ => 'Other…',
        },
      }),
    );
  }

  @override
  Future<PhoneSave> saveToPhone(LocalFile file) async {
    final channel = Platform.isAndroid
        ? _android
        : Platform.isIOS
        ? _ios
        : null;
    if (channel == null) {
      throw UnsupportedError('saveToPhone is for Android and iOS');
    }
    final where = await channel.invokeMethod<String>(
      'saveToPhone',
      _fileArgs(file),
    );
    return PhoneSave(switch (where) {
      'photos' => SavedTo.photos,
      'files' => SavedTo.files,
      _ => null,
    });
  }

  /// Test hooks only (`--save-received-to=DIR`): "Save as" answers
  /// `DIR\<suggested name>` instead of showing the dialog. Ignored in
  /// builds without test hooks.
  String? testSaveDir;

  @override
  Future<String?> pickSaveLocation(String suggestedName) async {
    if (!_desktopOs) return null;
    final testDir = testSaveDir;
    if (kTestHooks && testDir != null) {
      return '$testDir${Platform.pathSeparator}$suggestedName';
    }
    // No start folder: the system dialog opens where this app last saved
    // (Downloads or Documents the first time on Windows and macOS; GTK's
    // own choice on Linux).
    final location = await getSaveLocation(suggestedName: suggestedName);
    return location?.path;
  }

  /// Native on every computer: on macOS `FileManager.copyItem` keeps the
  /// quarantine mark unchanged (measured; `copyfile(COPYFILE_ALL)` rewrites
  /// it), and the copy is checked and re-marked if it went missing; on
  /// Windows the copy gets a `Zone.Identifier` stream (`ZoneId=3`) and the
  /// native side answers "marked" or why it could not be written; on Linux
  /// the copy gets default permissions, never the executable bit.
  @override
  Future<void> copyOut(String source, String destination) async {
    if (!_desktopOs) throw UnsupportedError('copyOut is for computers');
    final mark = await _desktop.invokeMethod<Object?>('copyOut', {
      'source': source,
      'destination': destination,
    });
    if (Platform.isWindows && mark != 'marked') {
      debugPrint(
        'FerryBeam: saved copy has no "from the Internet" mark ($mark): '
        '$destination',
      );
    }
  }

  /// Windows and macOS. The Linux runner has no drag source; files are
  /// saved with "Save as" there.
  @override
  bool get canDragOut => Platform.isWindows || Platform.isMacOS;

  @override
  Future<bool> dragOut(LocalFile file) async {
    if (!canDragOut) return false;
    return await _desktop.invokeMethod<bool>('dragOut', _fileArgs(file)) ??
        false;
  }

  @override
  Widget dropTarget({
    required Widget child,
    required ValueChanged<bool> onHover,
    required ValueChanged<List<String>> onDrop,
  }) {
    if (!_desktopOs) return child;
    return DropTarget(
      onDragEntered: (_) => onHover(true),
      onDragExited: (_) => onHover(false),
      onDragDone: (details) {
        onHover(false);
        onDrop([for (final f in details.files) f.path]);
      },
      child: child,
    );
  }

  @override
  Future<bool> autostartEnabled() async {
    if (!_desktopOs) return false;
    return await _desktop.invokeMethod<bool>('getAutostart') ?? false;
  }

  @override
  Future<void> setAutostart(bool enabled) async {
    if (!_desktopOs) return;
    await _desktop.invokeMethod<void>('setAutostart', enabled);
  }

  @override
  Future<void> quit() async {
    if (_desktopOs) {
      await _desktop.invokeMethod<void>('quit');
    } else {
      await SystemNavigator.pop();
    }
  }

  @override
  Future<void> configureTray({
    required String showLabel,
    required String quitLabel,
    required String tooltip,
    String? settingsLabel,
    String? fileMenuLabel,
    String? closeWindowLabel,
  }) async {
    if (!_desktopOs) return;
    await _desktop.invokeMethod<void>('configureTray', {
      'show': showLabel,
      'quit': quitLabel,
      'tooltip': tooltip,
      'settings': ?settingsLabel,
      'fileMenu': ?fileMenuLabel,
      'closeWindow': ?closeWindowLabel,
    });
  }

  @override
  Future<ApnsToken?> apnsToken() async {
    if (!Platform.isIOS) return null;
    final raw = await _ios.invokeMapMethod<String, Object?>('apnsToken');
    final token = raw?['token'];
    final topic = raw?['topic'];
    if (token is! String || topic is! String) return null;
    return ApnsToken(
      token: token,
      sandbox: raw?['sandbox'] == true,
      topic: topic,
    );
  }

  @override
  Future<void> setNotificationKeys(NotificationKeys keys) async {
    if (!Platform.isIOS) return;
    await _ios.invokeMethod<void>('setNotificationKeys', {
      'me': keys.me,
      'key': Uint8List.fromList(keys.openKey),
      'names': keys.names,
    });
  }

  @override
  Future<void> setTransferStatus(TransferStatus? status) async {
    if (Platform.isIOS) {
      await _ios.invokeMethod<void>('setTransfersActive', status != null);
      return;
    }
    if (!Platform.isAndroid) return;
    if (status == null) {
      await _android.invokeMethod<void>('stopTransferService');
    } else {
      await _android.invokeMethod<void>('updateTransferService', {
        'title': status.title,
        'text': status.text,
        'progress': status.progress == null
            ? -1
            : (status.progress! * 1000).round(),
      });
    }
  }

  @override
  Future<void> setMulticastLock(bool held) async {
    if (!Platform.isAndroid) return;
    await _android.invokeMethod<void>('setMulticastLock', held);
  }

  // ---------------------------------------------------------------- updates

  /// Google Play's installer: the store updates the app itself.
  static const _playStore = 'com.android.vending';

  @override
  Future<UpdateMode> updateMode() async {
    if (Platform.isWindows) {
      // The installer leaves its uninstaller next to the program; the
      // portable zip has none.
      final dir = File(Platform.resolvedExecutable).parent.path;
      return File('$dir\\unins000.exe').existsSync()
          ? UpdateMode.install
          : UpdateMode.download;
    }
    if (Platform.isMacOS) {
      // AppUpdater.swift: false on the disk image, when translocated, or
      // when Sparkle did not start.
      try {
        final canSelfUpdate = await _desktop.invokeMethod<bool>(
          'canSelfUpdate',
        );
        return canSelfUpdate == true ? UpdateMode.sparkle : UpdateMode.download;
      } on Object catch (e) {
        AppLog.warn('self-update not known: ${e.runtimeType}');
        return UpdateMode.download;
      }
    }
    if (Platform.isIOS) return UpdateMode.store;
    // Linux: the package for this copy ([linuxPackage]) opens in the
    // browser; the app installs nothing itself.
    if (Platform.isLinux) return UpdateMode.download;
    if (Platform.isAndroid) {
      try {
        // MainActivity.kt: getInstallSourceInfo (API 30+) or
        // getInstallerPackageName.
        final installer = await _android.invokeMethod<String>(
          'installerPackage',
        );
        return installer == _playStore
            ? UpdateMode.none
            : UpdateMode.systemInstall;
      } on PlatformException catch (e) {
        AppLog.warn('installer not known: ${e.code}');
        return UpdateMode.none;
      } on MissingPluginException {
        return UpdateMode.none;
      }
    }
    return UpdateMode.none;
  }

  /// Read once, from the folder of the running program.
  @override
  late final String? linuxPackage = Platform.isLinux
      ? readLinuxPackage(File(Platform.resolvedExecutable).parent.path)
      : null;

  /// Android: `ACTION_VIEW` (`MainActivity.kt`). iOS: `UIApplication.open`
  /// (`PhoneIntegration.swift`), which opens App Store pages only. The
  /// computers: [_open].
  @override
  Future<void> openUrl(String url) async {
    if (!isHttpsUrl(url)) throw ArgumentError.value(url, 'url', 'not https');
    await _open(url, 'openUrl');
  }

  /// As [openUrl], through the phones' and the Linux runner's `openLink`,
  /// which takes any `http` or `https` address.
  @override
  Future<void> openLink(String url) async {
    if (!isWebUrl(url)) {
      throw ArgumentError.value(url, 'url', 'not a web address');
    }
    await _open(url, 'openLink');
  }

  /// Windows: `rundll32 url.dll,FileProtocolHandler` hands the address to
  /// the default browser without a shell parsing it. macOS: `open`. Linux
  /// and the phones: [method] of their channel (the Linux runner hands the
  /// address to its default handler). [url] is already checked.
  Future<void> _open(String url, String method) async {
    // Parsed and written out again: characters a URL cannot hold are
    // percent-encoded, so the argument is one plain address.
    url = Uri.parse(url).toString();
    if (Platform.isWindows) {
      final root = Platform.environment['SystemRoot'] ?? r'C:\Windows';
      await Process.start('$root\\System32\\rundll32.exe', [
        'url.dll,FileProtocolHandler',
        url,
      ], mode: ProcessStartMode.detached);
    } else if (Platform.isMacOS) {
      await Process.start('/usr/bin/open', [
        url,
      ], mode: ProcessStartMode.detached);
    } else if (Platform.isLinux) {
      await _desktop.invokeMethod<void>(method, {'url': url});
    } else if (Platform.isAndroid) {
      await _android.invokeMethod<void>(method, {'url': url});
    } else if (Platform.isIOS) {
      await _ios.invokeMethod<void>(method, {'url': url});
    }
  }

  /// Windows: the installer (`windows/installer/ferrybeam.iss`) stops this
  /// process before it replaces the files and, because of `/RELAUNCH=1`,
  /// opens the new version when it is done. Android: `ACTION_VIEW` on the
  /// APK's `content://` address from FerryBeam's file provider
  /// (`MainActivity.kt`), which starts the system's package installer.
  @override
  Future<void> installUpdate(String installerPath) async {
    if (Platform.isAndroid) {
      await _android.invokeMethod<void>('installUpdate', {
        'path': installerPath,
      });
      return;
    }
    if (!Platform.isWindows) {
      throw UnsupportedError('installUpdate is for Windows and Android');
    }
    await Process.start(installerPath, const [
      '/VERYSILENT',
      '/SUPPRESSMSGBOXES',
      '/NORESTART',
      '/RELAUNCH=1',
    ], mode: ProcessStartMode.detached);
  }

  /// macOS: Sparkle (`AppUpdater.swift`), on the desktop channel.
  @override
  Future<AppUpdaterOutcome> updateApp({String? feedUrl}) async {
    if (!Platform.isMacOS) {
      throw UnsupportedError('updateApp is for macOS');
    }
    final outcome = await _desktop.invokeMethod<String>('updateApp', {
      'feedUrl': feedUrl,
    });
    return switch (outcome) {
      'finished' => AppUpdaterOutcome.finished,
      'cancelled' => AppUpdaterOutcome.cancelled,
      'notFound' => AppUpdaterOutcome.notFound,
      _ => AppUpdaterOutcome.failed,
    };
  }
}

/// Linux: the first line of the file `package` in [dir], the folder of the
/// program, trimmed ([PlatformServices.linuxPackage]); '' when there is no
/// such file or it cannot be read as text.
@visibleForTesting
String readLinuxPackage(String dir) {
  try {
    return File('$dir/package').readAsStringSync().split('\n').first.trim();
  } on FileSystemException {
    return '';
  } on FormatException {
    return '';
  }
}

/// iOS test hooks: relative paths in path-valued options are taken relative
/// to the app's data container ([home], `NSHomeDirectory()`), the directory
/// `xcrun devicectl device copy to/from --domain-type appDataContainer`
/// works in. A script cannot know the container's absolute path in advance,
/// and the process starts in `/`. Absolute paths stay as they are.
@visibleForTesting
List<String> iosTestPaths(List<String> args, String home) {
  const pathOptions = [
    'data-dir',
    'ticket-out',
    'send-file',
    'test-log',
    'shot-dir',
    'shot',
  ];
  if (home.isEmpty) return args;
  String resolve(String path) =>
      path.isEmpty || path.startsWith('/') ? path : '$home/$path';
  String withPath(String arg) {
    if (arg.startsWith('--join=@')) {
      return '--join=@${resolve(arg.substring('--join=@'.length))}';
    }
    for (final option in pathOptions) {
      final prefix = '--$option=';
      if (arg.startsWith(prefix)) {
        return '$prefix${resolve(arg.substring(prefix.length))}';
      }
    }
    return arg;
  }

  return [for (final arg in args) withPath(arg)];
}

class NativeNodeEnvironment {
  const NativeNodeEnvironment({
    required this.dataDir,
    required this.deviceName,
    this.keyEncryptionKey,
    this.outboxDir,
    this.updateDir,
  });

  final String dataDir;
  final String deviceName;

  /// iOS: where copies of picked files are kept (`lib/state/outbox.dart`).
  final String? outboxDir;

  /// Android: the folder a new APK is downloaded into, `<cache>/update`.
  /// The native side hands the system installer only files directly inside
  /// it ([PlatformServices.installUpdate]). Null elsewhere.
  final String? updateDir;

  /// `null` when the Keystore / keychain was unusable. On Android the core
  /// then falls back to a plain key file in app-private storage; on macOS
  /// and iOS the bridge refuses to start (`keychain_unavailable`).
  final Uint8List? keyEncryptionKey;
}
