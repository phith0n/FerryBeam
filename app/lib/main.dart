import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:flutter/services.dart' show appFlavor;
import 'package:flutter/widgets.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated_io.dart'
    show ExternalLibrary;

import 'app.dart';
import 'backend/backend.dart';
import 'backend/fake_backend.dart';
import 'backend/rust_backend.dart';
import 'dev/flags.dart';
import 'dev/test_hooks.dart';
import 'l10n/language.dart';
import 'launch_options.dart';
import 'platform/app_log.dart';
import 'platform/ble_bridge.dart';
import 'platform/clipboard_image.dart' show pasteDirectory;
import 'platform/ios_push.dart';
import 'platform/notification_permission.dart';
import 'platform/real_platform_services.dart';
import 'platform/rust_update_service.dart';
import 'platform/update_service.dart';
import 'platform/wifi_link_bridge.dart';
import 'src/rust/api/node.dart' show defaultDirs, writeLog;
import 'src/rust/frb_generated.dart';
import 'state/app_controller.dart';

Future<void> main(List<String> args) async {
  // On macOS and iOS the test-hooks build must be the `dev` flavor
  // (app.ferrybeam.dev): its own bundle identifier keeps it away from the
  // real app's keychain item, data directory and single instance.
  if (kTestHooks &&
      (Platform.isMacOS || Platform.isIOS) &&
      appFlavor != 'dev') {
    stderr.writeln(
      'test hooks on Apple platforms need --flavor dev; refusing to start',
    );
    exit(78);
  }
  WidgetsFlutterBinding.ensureInitialized();

  final platform = RealPlatformServices();
  await platform.init();
  // On Android the test-hooks build is the separate app app.ferrybeam.dev
  // (android/app/build.gradle.kts); FerryBeamApp.kt has checked this already.
  if (kTestHooks &&
      Platform.isAndroid &&
      await platform.androidPackageName() != 'app.ferrybeam.dev') {
    debugPrint('FerryBeam: test hooks outside app.ferrybeam.dev; refusing');
    exit(78);
  }
  final options = LaunchOptions.parse(
    await platform.launchArgs(args),
    environment: Platform.environment,
  );
  // macOS: a second FerryBeam hands over to the first one and exits. Only
  // builds with test hooks run a separate node next to it (`--data-dir`).
  if (!await platform.claimInstance(
    separateNode: kTestHooks && options.dataDir != null,
  )) {
    return;
  }

  final devicePlatform = Platform.isAndroid
      ? DevicePlatform.android
      : Platform.isMacOS
      ? DevicePlatform.macos
      : Platform.isIOS
      ? DevicePlatform.ios
      : Platform.isLinux
      ? DevicePlatform.linux
      : DevicePlatform.windows;

  // The real core. Builds with test hooks can run the in-memory demo backend
  // instead (`--backend=fake` or FERRYBEAM_BACKEND=fake); in other builds
  // `kTestHooks` is a constant false and that branch is compiled out.
  final FerryBeamBackend backend;
  NodeConfig config;
  String? outboxDir;
  BleBridge? ble;
  WifiLinkBridge? wifiLink;
  UpdateController? updates;
  if (kTestHooks && options.fakeBackend) {
    backend = FakeBackend(
      selfPlatform: devicePlatform,
      // The made-up content in the language on screen.
      language: shownLanguage(options.locale),
      autoSimulate: options.script,
    );
    config = NodeConfig(
      dataDir: '',
      deviceName: Platform.isAndroid ? 'Pixel 8' : Platform.localHostname,
      platform: devicePlatform,
    );
  } else {
    await RustLib.init(externalLibrary: _bridgeLibrary());
    // Kept in memory until the node opens the log file in its data dir.
    AppLog.sink = (level, message) => writeLog(level: level, message: message);
    AppLog.info(
      'app starting (${Platform.operatingSystem} '
      '${Platform.operatingSystemVersion})',
    );
    final env = await _nodeEnvironment(platform, options);
    final rust = RustBackend(
      // Builds with test hooks never touch FerryBeam's official relay or
      // server: left at its default, the relay is iroh's public one and no
      // server is used (the settings page still shows the default).
      officialServices: !kTestHooks,
      keyEncryptionKey: env.keyEncryptionKey,
      // The core's mDNS opens its own multicast socket on UDP 5353, which an
      // iOS app may only do with Apple's multicast entitlement (not granted
      // to FerryBeam yet). Without it devices still find each other through
      // the relay and pairing codes; see docs/development/platform-notes.md
      // (iOS).
      enableMdns: !Platform.isIOS,
      // Every app platform; one whose native side is not there yet simply
      // never attaches (platform/ble_bridge.dart).
      enableBle: true,
      logDirectives: options.logDirectives,
    );
    backend = rust;
    ble = BleBridge(RustBleNode(rust));
    // The two platforms with a native side (docs/architecture/wifi-link.md).
    if (Platform.isWindows || Platform.isAndroid) {
      wifiLink = WifiLinkBridge(RustWifiLinkNode(rust));
    }
    // Computers: pictures pasted into the send box, swept the same way.
    outboxDir = env.outboxDir ?? (platform.isDesktop ? pasteDirectory() : null);
    updates = _updateController(platform, options, env.updateDir);
    config = NodeConfig(
      dataDir: env.dataDir,
      deviceName: options.deviceName ?? env.deviceName,
      platform: devicePlatform,
    );
  }
  final controller = AppController(
    backend,
    outboxDir: outboxDir,
    ble: ble,
    wifiLink: wifiLink,
    updates: updates,
  );
  // The chosen theme and language are known before the first frame, so the
  // app never shows itself in the wrong ones first.
  controller.loadPrefs(config.dataDir);

  runApp(
    FerryBeamApp(controller: controller, platform: platform, options: options),
  );

  await controller.init(config);
  // Previews and exports only ever reach files below this directory; the
  // native side refuses anything else.
  final filesRoot = backend.filesRoot;
  if (filesRoot != null) await platform.setFilesRoot(filesRoot);

  if (kTestHooks && options.hooks.any) {
    unawaited(
      TestHooks(
        options.hooks,
        controller,
        platform,
        allowAutoAccept: options.dataDir != null,
      ).run(),
    );
  }

  if (Platform.isAndroid) {
    await platform.setMulticastLock(true);
    // Asks for notification permission once another device is paired,
    // never on a fresh install's first launch.
    NotificationPermission(controller, platform).start();
  }
  if (Platform.isIOS && backend is RustBackend) {
    // Asks for notification permission the same way (docs/development/
    // app.md, "iOS background time, push and the notification service
    // extension").
    unawaited(IosPush(controller, backend, platform).start());
  }
  // Both permission questions go through AppController.systemDialog, so
  // they never show at the same time, whichever comes first.
  await controller.enableBluetooth();
}

/// The update check over the bridge, against FerryBeam's own signed
/// manifest. Builds with test hooks never reach FerryBeam's servers by
/// themselves: they look for updates only when given `--update-url` and
/// `--update-key-file`, and then only there; on a Mac Sparkle then reads the
/// feed next to that manifest, never FerryBeam's own. [downloadRoot]: the
/// native side's update folder (Android); elsewhere the controller's default.
UpdateController? _updateController(
  RealPlatformServices platform,
  LaunchOptions options,
  String? downloadRoot,
) {
  UpdateSource? testSource;
  if (kTestHooks) {
    final url = options.updateUrl;
    final keyFile = options.updateKeyFile;
    if (url == null || keyFile == null) return null;
    try {
      testSource = UpdateSource(
        manifestUrl: url,
        publicKeyPem: File(keyFile).readAsStringSync(),
      );
    } on FileSystemException catch (e) {
      debugPrint('FerryBeam: update key not read: ${e.message}');
      return null;
    }
  }
  return UpdateController(
    service: RustUpdateService(testSource: testSource),
    platform: platform,
    downloadRoot: downloadRoot,
    // Null in builds without test hooks: Sparkle reads SUFeedURL.
    sparkleFeedUrl: testSource?.sparkleFeedUrl,
  );
}

class _NodeEnvironment {
  const _NodeEnvironment({
    required this.dataDir,
    required this.deviceName,
    this.keyEncryptionKey,
    this.outboxDir,
    this.updateDir,
  });

  final String dataDir;
  final String deviceName;
  final Uint8List? keyEncryptionKey;
  final String? outboxDir;
  final String? updateDir;
}

/// The bridge library, always from inside the installed app.
/// flutter_rust_bridge's default loader would first try
/// `<current directory>/rust/target/release/` (and a directory named by the
/// environment variable `FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR`), so a
/// stale build or a planted library there would run inside FerryBeam.
///
/// * Windows: the DLL next to the program.
/// * macOS: the framework in the app bundle,
///   `FerryBeam.app/Contents/Frameworks/ferrybeam_bridge.framework`, by
///   absolute path (a relative path would be resolved against the current
///   directory). The runner already links it, so this opens the copy that
///   is loaded; Hardened Runtime library validation refuses code not signed
///   by the same team, and ignores `DYLD_*` variables.
/// * iOS: the framework in the app bundle,
///   `Runner.app/Frameworks/ferrybeam_bridge.framework`, by absolute path,
///   like macOS. The runner links it, and iOS only runs code signed into the
///   app anyway.
/// * Linux: `lib/libferrybeam_bridge.so` in the bundle, by absolute path
///   (a relative one would be resolved against the current directory). The
///   runner already links it, so this opens the copy that is loaded.
/// * Android loads the library packaged in the APK by name.
ExternalLibrary? _bridgeLibrary() {
  if (Platform.isLinux) {
    // .../bundle/ferrybeam
    final dir = File(Platform.resolvedExecutable).parent.path;
    return ExternalLibrary.open('$dir/lib/libferrybeam_bridge.so');
  }
  if (Platform.isWindows) {
    final dir = File(Platform.resolvedExecutable).parent.path;
    return ExternalLibrary.open('$dir\\ferrybeam_bridge.dll');
  }
  if (Platform.isIOS) {
    // .../Runner.app/Runner
    final app = File(Platform.resolvedExecutable).parent.path;
    return ExternalLibrary.open(
      '$app/Frameworks/ferrybeam_bridge.framework/ferrybeam_bridge',
    );
  }
  if (Platform.isMacOS) {
    // .../FerryBeam.app/Contents/MacOS/FerryBeam
    final contents = File(Platform.resolvedExecutable).parent.parent.path;
    return ExternalLibrary.open(
      '$contents/Frameworks/ferrybeam_bridge.framework/ferrybeam_bridge',
    );
  }
  return null;
}

/// Where the node keeps its data (received files included, under `files/`)
/// and how the identity key is protected:
///
/// * Windows: `%LOCALAPPDATA%\FerryBeam` (known folder, resolved in Rust);
///   DPAPI in Rust. Test-hook builds ("FerryBeam Dev", a separate app next
///   to an installed FerryBeam) use `FerryBeam-dev` beside it, as on macOS.
/// * Android: app-private `files/ferrybeam` and a Keystore-wrapped
///   key-encryption key, both from Kotlin.
/// * macOS: `~/Library/Application Support/FerryBeam` and a key-encryption
///   key from the keychain, both from Swift. Without the key the node
///   refuses to start (no unprotected key file).
/// * iOS: `Library/Application Support/FerryBeam` (excluded from backups)
///   and a key-encryption key from the keychain, both from Swift. Without
///   the key the node refuses to start.
/// * Linux: `app.ferrybeam` (the application ID, so it never meets the
///   command-line client's `ferrybeam`) in `$XDG_DATA_HOME`, by default
///   `~/.local/share`, resolved in Rust; the core's plain key file, which
///   only its owner can read. Test-hook builds use the dev application ID's
///   `app.ferrybeam.dev` beside it.
/// * `--data-dir=PATH`: that directory.
Future<_NodeEnvironment> _nodeEnvironment(
  RealPlatformServices platform,
  LaunchOptions options,
) async {
  if (Platform.isAndroid || Platform.isMacOS || Platform.isIOS) {
    final env = await platform.nativeNodeEnvironment();
    final override = options.dataDir;
    return _NodeEnvironment(
      dataDir: override ?? env.dataDir,
      deviceName: env.deviceName,
      keyEncryptionKey: env.keyEncryptionKey,
      outboxDir: env.outboxDir,
      updateDir: env.updateDir,
    );
  }
  final dirs = await defaultDirs();
  final override = options.dataDir;
  final sep = Platform.pathSeparator;
  final linux = Platform.isLinux;
  final standard =
      dirs.dataDir ??
      (linux
          ? '${Platform.environment['HOME'] ?? Directory.systemTemp.path}'
                '/.local/share/app.ferrybeam'
          : '${Platform.environment['LOCALAPPDATA'] ?? Directory.systemTemp.path}'
                '${sep}FerryBeam');
  return _NodeEnvironment(
    dataDir:
        override ??
        (kTestHooks ? (linux ? '$standard.dev' : '$standard-dev') : standard),
    deviceName: Platform.localHostname,
  );
}
