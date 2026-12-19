import 'dart:async';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui';

import 'package:flutter/services.dart' show appFlavor;
import 'package:flutter/widgets.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated_io.dart'
    show ExternalLibrary;

import 'app.dart';
import 'backend/backend.dart';
import 'backend/fake_backend.dart';
import 'backend/connection_choice.dart';
import 'backend/relay_choice.dart';
import 'backend/rust_backend.dart';
import 'dev/flags.dart';
import 'dev/test_hooks.dart';
import 'launch_options.dart';
import 'platform/real_platform_services.dart';
import 'src/rust/api/node.dart' show defaultDirs;
import 'src/rust/frb_generated.dart';
import 'state/app_controller.dart';
import 'ui/settings/probe_page.dart';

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

  final language =
      options.locale?.languageCode ??
      PlatformDispatcher.instance.locale.languageCode;
  final devicePlatform = Platform.isAndroid
      ? DevicePlatform.android
      : Platform.isMacOS
      ? DevicePlatform.macos
      : Platform.isIOS
      ? DevicePlatform.ios
      : DevicePlatform.windows;

  // The real core. Builds with test hooks can run the in-memory demo backend
  // instead (`--backend=fake` or FERRYBEAM_BACKEND=fake); in other builds
  // `kTestHooks` is a constant false and that branch is compiled out.
  final FerryBeamBackend backend;
  NodeConfig config;
  String? outboxDir;
  if (kTestHooks && options.fakeBackend) {
    backend = FakeBackend(
      selfPlatform: devicePlatform,
      chinese: language == 'zh',
      autoSimulate: options.script,
    );
    config = NodeConfig(
      dataDir: '',
      deviceName: Platform.isAndroid ? 'Pixel 8' : Platform.localHostname,
      platform: devicePlatform,
    );
  } else {
    await RustLib.init(externalLibrary: _bridgeLibrary());
    final env = await _nodeEnvironment(platform, options);
    backend = RustBackend(
      keyEncryptionKey: env.keyEncryptionKey,
      // The core's mDNS opens its own multicast socket on UDP 5353, which an
      // iOS app may only do with Apple's multicast entitlement (not granted
      // to FerryBeam yet). Without it devices still find each other through
      // the relay and pairing codes; see docs/ios.md.
      enableMdns: !Platform.isIOS,
      logDirectives: options.logDirectives,
      logFile: options.logFile,
    );
    outboxDir = env.outboxDir;
    config = NodeConfig(
      dataDir: env.dataDir,
      deviceName: options.deviceName ?? env.deviceName,
      platform: devicePlatform,
      downloadDir: env.downloadDir,
    );
  }
  final controller = AppController(backend, outboxDir: outboxDir);

  runApp(
    FerryBeamApp(
      controller: controller,
      platform: platform,
      options: options,
      diagnosticsBuilder: switch (backend) {
        final RustBackend rust => (context) => ProbePage(backend: rust),
        _ => null,
      },
    ),
  );

  // A fresh install (no identity yet) starts on FerryBeam's own relay when
  // the build names one; otherwise the core's default (iroh's public relays)
  // stays. Existing installations keep whatever the user chose.
  final freshInstall =
      config.dataDir.isNotEmpty &&
      !File('${config.dataDir}${Platform.pathSeparator}identity.key')
          .existsSync();
  await controller.init(config);
  // Previews and exports only ever reach files below this directory; the
  // native side refuses anything else.
  final filesRoot = backend.filesRoot;
  if (filesRoot != null) await platform.setFilesRoot(filesRoot);
  if (freshInstall && kOfficialRelay.isNotEmpty) {
    // "Automatic" means the official relay in builds that have one.
    await controller.updateConnection(
      server: ServerMode.auto,
      rule: SlowLineRule.auto,
    );
  }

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
    await platform.requestNotificationPermission();
    await platform.setMulticastLock(true);
  }
}

class _NodeEnvironment {
  const _NodeEnvironment({
    required this.dataDir,
    required this.deviceName,
    this.downloadDir,
    this.keyEncryptionKey,
    this.outboxDir,
  });

  final String dataDir;
  final String deviceName;
  final String? downloadDir;
  final Uint8List? keyEncryptionKey;
  final String? outboxDir;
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
/// * Android loads the library packaged in the APK by name.
ExternalLibrary? _bridgeLibrary() {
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

/// Where the node keeps its data and saves downloads, and how the identity
/// key is protected:
///
/// * Windows: `%LOCALAPPDATA%\FerryBeam`, downloads to the user's
///   Downloads\FerryBeam (known folders, resolved in Rust); DPAPI in Rust.
/// * Android: app-private `files/ferrybeam`, public `Download/FerryBeam`, and
///   a Keystore-wrapped key-encryption key, all from Kotlin.
/// * macOS: `~/Library/Application Support/FerryBeam`, `~/Downloads/FerryBeam`
///   and a key-encryption key from the keychain, all from Swift. Without
///   the key the node refuses to start (no unprotected fallback).
/// * iOS: `Library/Application Support/FerryBeam` (excluded from backups),
///   downloads into `Documents` (shown by the Files app), and a
///   key-encryption key from the keychain, all from Swift. Without the key
///   the node refuses to start.
/// * `--data-dir=PATH`: that directory, downloads to `PATH/downloads`.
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
      // On macOS and iOS a data-dir override keeps test downloads out of the
      // user's folders, as on Windows (core default `<data_dir>/downloads`).
      downloadDir: (Platform.isMacOS || Platform.isIOS) && override != null
          ? null
          : env.downloadDir,
      keyEncryptionKey: env.keyEncryptionKey,
      outboxDir: env.outboxDir,
    );
  }
  final dirs = await defaultDirs();
  final override = options.dataDir;
  final sep = Platform.pathSeparator;
  return _NodeEnvironment(
    dataDir:
        override ??
        dirs.dataDir ??
        '${Platform.environment['LOCALAPPDATA'] ?? Directory.systemTemp.path}'
            '${sep}FerryBeam',
    deviceName: Platform.localHostname,
    // With a data-dir override, keep test downloads out of the user's
    // Downloads folder: the core's default is `<data_dir>/downloads`.
    downloadDir: override != null ? null : dirs.downloadDir,
  );
}
