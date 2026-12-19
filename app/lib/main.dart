import 'dart:async';
import 'dart:io';
import 'dart:ui';

import 'package:flutter/widgets.dart';

import 'app.dart';
import 'backend/backend.dart';
import 'backend/fake_backend.dart';
import 'launch_options.dart';
import 'platform/real_platform_services.dart';
import 'src/rust/frb_generated.dart';
import 'state/app_controller.dart';
import 'ui/settings/probe_page.dart';

Future<void> main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();

  final platform = RealPlatformServices();
  await platform.init();
  final options = LaunchOptions.parse(await platform.launchArgs(args));

  // Loads the Rust library. Phase one only uses it for the connection
  // self-check; the app itself still runs on the fake backend.
  var rustAvailable = true;
  try {
    await RustLib.init();
  } catch (e) {
    rustAvailable = false;
    debugPrint('FB_PROBE rust library unavailable: $e');
  }

  if (rustAvailable && options.open == 'probe') {
    unawaited(runHeadlessProbe());
  }

  final language =
      options.locale?.languageCode ??
      PlatformDispatcher.instance.locale.languageCode;
  final devicePlatform = Platform.isAndroid
      ? DevicePlatform.android
      : DevicePlatform.windows;

  // Phase two: replace with RustBackend(). Nothing else in the app changes.
  final FerryBeamBackend backend = FakeBackend(
    selfPlatform: devicePlatform,
    chinese: language == 'zh',
    autoSimulate: options.script,
  );
  final controller = AppController(backend);

  runApp(
    FerryBeamApp(
      controller: controller,
      platform: platform,
      options: options,
      diagnosticsBuilder: rustAvailable
          ? (context) => const ProbePage()
          : null,
    ),
  );

  await controller.init(
    NodeConfig(
      dataDir: '',
      deviceName: Platform.isAndroid ? 'Pixel 8' : Platform.localHostname,
      platform: devicePlatform,
    ),
  );

  if (Platform.isAndroid) {
    await platform.requestNotificationPermission();
    await platform.setMulticastLock(true);
  }
}
