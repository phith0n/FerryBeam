import 'dart:async';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui';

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
  WidgetsFlutterBinding.ensureInitialized();

  final platform = RealPlatformServices();
  await platform.init();
  final options = LaunchOptions.parse(
    await platform.launchArgs(args),
    environment: Platform.environment,
  );

  final language =
      options.locale?.languageCode ??
      PlatformDispatcher.instance.locale.languageCode;
  final devicePlatform = Platform.isAndroid
      ? DevicePlatform.android
      : DevicePlatform.windows;

  // The real core. Builds with test hooks can run the in-memory demo backend
  // instead (`--backend=fake` or FERRYBEAM_BACKEND=fake); in other builds
  // `kTestHooks` is a constant false and that branch is compiled out.
  final FerryBeamBackend backend;
  NodeConfig config;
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
      logDirectives: options.logDirectives,
      logFile: options.logFile,
    );
    config = NodeConfig(
      dataDir: env.dataDir,
      deviceName: options.deviceName ?? env.deviceName,
      platform: devicePlatform,
      downloadDir: env.downloadDir,
    );
  }
  final controller = AppController(backend);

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
  });

  final String dataDir;
  final String deviceName;
  final String? downloadDir;
  final Uint8List? keyEncryptionKey;
}

/// The bridge library. On Windows it is always the DLL next to the program:
/// flutter_rust_bridge's default loader would first try
/// `<current directory>\rust\target\release\` (and a directory named by an
/// environment variable), so a stale build or a planted DLL there would run
/// inside FerryBeam. Elsewhere the default loader is fine (Android loads the
/// library packaged in the APK by name).
ExternalLibrary? _bridgeLibrary() {
  if (!Platform.isWindows) return null;
  final dir = File(Platform.resolvedExecutable).parent.path;
  return ExternalLibrary.open('$dir\\ferrybeam_bridge.dll');
}

/// Where the node keeps its data and saves downloads, and how the identity
/// key is protected:
///
/// * Windows: `%LOCALAPPDATA%\FerryBeam`, downloads to the user's
///   Downloads\FerryBeam (known folders, resolved in Rust); DPAPI in Rust.
/// * Android: app-private `files/ferrybeam`, public `Download/FerryBeam`, and
///   a Keystore-wrapped key-encryption key, all from Kotlin.
/// * `--data-dir=PATH`: that directory, downloads to `PATH/downloads`.
Future<_NodeEnvironment> _nodeEnvironment(
  RealPlatformServices platform,
  LaunchOptions options,
) async {
  if (Platform.isAndroid) {
    final env = await platform.androidNodeEnvironment();
    return _NodeEnvironment(
      dataDir: options.dataDir ?? env.dataDir,
      deviceName: env.deviceName,
      downloadDir: env.downloadDir,
      keyEncryptionKey: env.keyEncryptionKey,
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
