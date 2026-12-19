import 'dart:async';
import 'dart:io';

import 'package:desktop_drop/desktop_drop.dart';
import 'package:file_selector/file_selector.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:pasteboard/pasteboard.dart';

import '../dev/flags.dart';
import 'platform_services.dart';

/// [PlatformServices] for the real Windows and Android apps.
///
/// Two small method channels reach code that lives in this repository
/// (`windows/runner/desktop_integration.cpp`, `android/.../MainActivity.kt`);
/// the rest goes through plugins. See docs/app.md for why each was chosen.
class RealPlatformServices implements PlatformServices {
  static const _desktop = MethodChannel('app.ferrybeam/desktop');
  static const _android = MethodChannel('app.ferrybeam/android');

  final _shares = StreamController<SharedPayload>.broadcast();

  @override
  bool get isDesktop => Platform.isWindows;

  @override
  bool get isAndroid => Platform.isAndroid;

  @override
  bool get canScan => Platform.isAndroid;

  @override
  Future<void> init() async {
    if (Platform.isAndroid) {
      _android.setMethodCallHandler((call) async {
        if (call.method == 'onShare') {
          final share = _decodeShare(call.arguments);
          if (share != null) _shares.add(share);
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

  @override
  Future<SharedPayload?> takeInitialShare() async {
    if (!Platform.isAndroid) return null;
    return _decodeShare(
      await _android.invokeMethod<Object?>('takeInitialShare'),
    );
  }

  /// Launch arguments: `main`'s args on Windows, the `fb_args` intent extra
  /// on Android.
  ///
  /// Android has no product use for launch options, so without test hooks
  /// the intent extra is never read (Kotlin refuses it as well).
  Future<List<String>> launchArgs(List<String> mainArgs) async {
    if (!Platform.isAndroid) return mainArgs;
    if (!kTestHooks) return const [];
    final extra = await _android.invokeMethod<String>('launchArgs');
    if (extra == null || extra.trim().isEmpty) return mainArgs;
    return extra.trim().split(RegExp(r'\s+'));
  }

  /// Android only: where the node lives, the device name, and the
  /// key-encryption key unwrapped from the Android Keystore
  /// (`KeyVault.kt`). See `rust/src/keys.rs`.
  Future<AndroidNodeEnvironment> androidNodeEnvironment() async {
    final raw = await _android.invokeMapMethod<String, Object?>(
      'nodeEnvironment',
    );
    if (raw == null) {
      throw StateError('nodeEnvironment returned nothing');
    }
    return AndroidNodeEnvironment(
      dataDir: raw['dataDir']! as String,
      downloadDir: raw['downloadDir'] as String?,
      deviceName: raw['deviceName'] as String? ?? 'Android',
      keyEncryptionKey: raw['keyEncryptionKey'] as Uint8List?,
    );
  }

  @override
  Future<List<String>> pickFiles() async {
    final files = await openFiles();
    return [for (final f in files) f.path];
  }

  @override
  Future<String?> pickDirectory() => getDirectoryPath();

  @override
  Future<SharedPayload> readClipboard() async {
    if (Platform.isWindows) {
      final files = await Pasteboard.files();
      if (files.isNotEmpty) return SharedPayload(paths: files);
    }
    final data = await Clipboard.getData(Clipboard.kTextPlain);
    return SharedPayload(text: data?.text);
  }

  @override
  Future<void> copyText(String text) =>
      Clipboard.setData(ClipboardData(text: text));

  @override
  Future<bool> requestNotificationPermission() async {
    if (!Platform.isAndroid) return true;
    return await _android.invokeMethod<bool>('requestNotificationPermission') ??
        false;
  }

  /// Shown natively on both platforms: a notification on the `arrivals` or
  /// `actions` channel on Android, a toast through the tray icon on Windows.
  @override
  Future<void> notify(AppNotification notification) async {
    final args = {
      'id': notification.id,
      'title': notification.title,
      'body': notification.body,
      'important': notification.important,
    };
    try {
      if (Platform.isAndroid) {
        await _android.invokeMethod<void>('notify', args);
      } else if (Platform.isWindows) {
        await _desktop.invokeMethod<void>('notify', args);
      }
    } on PlatformException catch (e) {
      debugPrint('notification not shown: ${e.message}');
    }
  }

  @override
  bool get appInForeground =>
      WidgetsBinding.instance.lifecycleState == AppLifecycleState.resumed;

  @override
  Future<void> reveal(String path) async {
    if (Platform.isWindows) {
      await Process.start('explorer.exe', ['/select,', path]);
    }
  }

  @override
  Widget dropTarget({
    required Widget child,
    required ValueChanged<bool> onHover,
    required ValueChanged<List<String>> onDrop,
  }) {
    if (!Platform.isWindows) return child;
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
    if (!Platform.isWindows) return false;
    return await _desktop.invokeMethod<bool>('getAutostart') ?? false;
  }

  @override
  Future<void> setAutostart(bool enabled) async {
    if (!Platform.isWindows) return;
    await _desktop.invokeMethod<void>('setAutostart', enabled);
  }

  @override
  Future<void> quit() async {
    if (Platform.isWindows) {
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
  }) async {
    if (!Platform.isWindows) return;
    await _desktop.invokeMethod<void>('configureTray', {
      'show': showLabel,
      'quit': quitLabel,
      'tooltip': tooltip,
    });
  }

  @override
  Future<void> setTransferStatus(TransferStatus? status) async {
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
}

class AndroidNodeEnvironment {
  const AndroidNodeEnvironment({
    required this.dataDir,
    required this.deviceName,
    this.downloadDir,
    this.keyEncryptionKey,
  });

  final String dataDir;
  final String deviceName;
  final String? downloadDir;

  /// `null` when the Keystore was unusable; the core then falls back to a
  /// plain key file in app-private storage.
  final Uint8List? keyEncryptionKey;
}
