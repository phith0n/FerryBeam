import 'dart:async';
import 'dart:convert';
import 'dart:ffi' show Abi;
import 'dart:io';

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/platform/real_platform_services.dart'
    show readLinuxPackage;
import 'package:ferrybeam/platform/rust_update_service.dart';
import 'package:ferrybeam/platform/update_service.dart';
import 'package:ferrybeam/src/rust/api/update.dart'
    show FbReleaseNotes, FbUpdate, FbUrgency;
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/ui/widgets/adaptive.dart' show FbSwitch;
import 'package:flutter/services.dart' show PlatformException;
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

const _v120 = AppUpdate(
  version: '1.2.0',
  url: 'https://ferrybeam.com/download/windows/FerryBeam-Setup.exe',
  sha256: 'ab',
  size: 1000,
  portableUrl: 'https://ferrybeam.com/download/windows/FerryBeam-portable.zip',
);

const _v130 = AppUpdate(
  version: '1.3.0',
  url: 'https://ferrybeam.com/download/windows/FerryBeam-Setup.exe',
  sha256: 'cd',
  size: 2000,
);

const _dmg120 = AppUpdate(
  version: '1.2.0',
  url: 'https://dl.ferrybeam.com/macos/FerryBeam-1.2.0.dmg',
  sha256: '12',
  size: 4000,
);

const _deb120 = AppUpdate(
  version: '1.2.0',
  url: 'https://dl.ferrybeam.com/releases/1.2.0/FerryBeam-1.2.0-linux-x64.deb',
  sha256: '34',
  size: 5000,
);

const _apk120 = AppUpdate(
  version: '1.2.0',
  url: 'https://dl.ferrybeam.com/android/FerryBeam-1.2.0.apk',
  sha256: 'ef',
  size: 3000,
);

/// What the bridge answers on iPhone when the App Store has 1.2.
const _store12 = AppUpdate(
  version: '1.2',
  url: 'https://apps.apple.com/app/id6838398416',
  sha256: '',
  size: 0,
);

/// [_v120] with notes, important for 1.1.0.
const _v120important = AppUpdate(
  version: '1.2.0',
  url: 'https://ferrybeam.com/download/windows/FerryBeam-Setup.exe',
  sha256: 'ab',
  size: 1000,
  notes: {'en': '• Faster sending\n• See https://example.com', 'zh': '• 更快'},
  urgency: UpdateUrgency.important,
);

/// [_v120], required for 1.1.0.
const _v120required = AppUpdate(
  version: '1.2.0',
  url: 'https://ferrybeam.com/download/windows/FerryBeam-Setup.exe',
  sha256: 'ab',
  size: 1000,
  urgency: UpdateUrgency.required,
);

/// What the last run remembered for this test's app version (1.1.0).
const _rememberedRequired = UrgentUpdate(
  appVersion: '1.1.0',
  version: '1.2.0',
  urgency: UpdateUrgency.required,
);

/// Answers checks with [answer] (or throws [checkError]); a download waits
/// for [downloadGate] when set, reports [progressSteps] and fails with
/// [downloadError]. A download that works leaves a file of the package's
/// size at its destination, as the bridge does.
class FakeUpdateService implements UpdateService {
  AppUpdate? answer;
  Object? checkError;

  /// When set, a check waits for it.
  Completer<void>? checkGate;

  final List<(String, String)> checks = [];

  Completer<void>? downloadGate;
  List<int> progressSteps = const [];
  Object? downloadError;
  final List<(AppUpdate, String)> downloads = [];

  /// Called with each progress report while a download is waiting.
  void Function(int)? progress;

  @override
  Future<AppUpdate?> check(String platform, String currentVersion) async {
    checks.add((platform, currentVersion));
    final gate = checkGate;
    if (gate != null) await gate.future;
    final error = checkError;
    if (error != null) throw error;
    return answer;
  }

  @override
  Future<void> download(
    AppUpdate update,
    String dest,
    void Function(int received) onProgress,
  ) async {
    downloads.add((update, dest));
    progress = onProgress;
    for (final step in progressSteps) {
      onProgress(step);
    }
    final gate = downloadGate;
    if (gate != null) await gate.future;
    final error = downloadError;
    if (error != null) throw error;
    File(dest).writeAsBytesSync(List.filled(update.size, 0));
    onProgress(update.size);
  }
}

class _H {
  _H(this.backend, this.controller, this.platform, this.service);

  final FakeBackend backend;
  final AppController controller;
  final NoopPlatformServices platform;
  final FakeUpdateService service;

  UpdateController get updates => controller.updates!;

  Future<void> close(WidgetTester tester) async {
    await tester.pumpWidget(const SizedBox());
    controller.dispose();
    await backend.shutdown();
  }
}

late Directory _downloads;

Future<_H> _pump(
  WidgetTester tester, {
  required UpdateMode mode,
  FakeUpdateService? service,
  bool desktop = true,
  bool android = false,
  bool ios = false,
  bool mac = false,
  String? linuxPackage,
  Abi abi = Abi.linuxX64,
  Size size = const Size(1200, 1600),
  UiPrefs uiPrefs = const UiPrefs(),
  int tab = 0,
  int others = 3,
  String? sparkleFeedUrl,
  DateTime Function()? clock,
  Locale locale = const Locale('en'),
  ThemeMode? themeMode,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);

  final fake = service ?? FakeUpdateService();
  final backend = FakeBackend(autoSimulate: false, otherDevices: others);
  final platform = NoopPlatformServices(
    isDesktop: desktop,
    isAndroid: android,
    isIOS: ios,
    isMacOS: mac,
    linuxPackage: linuxPackage,
  )..updateModeAnswer = mode;
  final updates = UpdateController(
    service: fake,
    platform: platform,
    currentVersion: '1.1.0',
    downloadRoot: _downloads.path,
    sparkleFeedUrl: sparkleFeedUrl,
    clock: clock,
    abi: abi,
  );
  final controller = AppController(backend, updates: updates)
    ..setUiPrefs(uiPrefs);
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: platform,
      options: LaunchOptions(locale: locale, themeMode: themeMode, tab: tab),
    ),
  );
  unawaited(
    controller.init(
      const NodeConfig(
        dataDir: '',
        deviceName: 'Test PC',
        platform: DevicePlatform.windows,
      ),
    ),
  );
  for (var i = 0; i < 8 && !controller.ready; i++) {
    await tester.pump();
  }
  expect(controller.ready, isTrue);
  await tester.pump();
  await tester.pump();
  return _H(backend, controller, platform, fake);
}

/// Past the first automatic check (15 seconds after start).
Future<void> _firstCheck(WidgetTester tester) async {
  await tester.pump(const Duration(seconds: 16));
  await tester.pump();
  await tester.pump();
}

/// The window loses the focus and gets it back.
Future<void> _refocus(WidgetTester tester) async {
  tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
  tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
  await tester.pump();
  await tester.pump();
}

Finder _key(String key) => find.byKey(ValueKey(key));

Future<void> _openSettings(WidgetTester tester) async {
  await tester.tap(find.byIcon(Icons.tune_outlined).first);
  await tester.pump();
  await tester.pump();
}

Future<void> _toAbout(WidgetTester tester, String key) async {
  await tester.ensureVisible(_key(key));
  await tester.pump();
}

void main() {
  setUp(() {
    _downloads = Directory.systemTemp.createTempSync('fb-update-test-');
  });
  tearDown(() {
    if (_downloads.existsSync()) _downloads.deleteSync(recursive: true);
  });

  testWidgets('no newer version: nothing on the main screen, About can check', (
    tester,
  ) async {
    final h = await _pump(tester, mode: UpdateMode.install);
    expect(h.service.checks, isEmpty, reason: 'not before 15 seconds');
    await _firstCheck(tester);
    expect(h.service.checks, [('windows', '1.1.0')]);
    expect(_key('update-banner'), findsNothing);
    expect(_key('nav-badge-2'), findsNothing);

    await _openSettings(tester);
    await _toAbout(tester, 'update-check-row');
    expect(find.text('Check for updates'), findsOneWidget);
    // An automatic check says nothing about its outcome.
    expect(find.text('FerryBeam is up to date.'), findsNothing);
    await h.close(tester);
  });

  testWidgets('a newer version: banner and badge (wide window)', (
    tester,
  ) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    expect(_key('update-banner'), findsOneWidget);
    expect(find.text('FerryBeam 1.2.0 is available.'), findsOneWidget);
    expect(
      find.descendant(of: _key('update-banner'), matching: find.text('Update')),
      findsOneWidget,
    );
    expect(_key('nav-badge-2'), findsOneWidget);
    await h.close(tester);
  });

  testWidgets('a newer version: banner and badge (phone)', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.systemInstall,
      desktop: false,
      android: true,
      size: const Size(390, 844),
      service: FakeUpdateService()..answer = _apk120,
    );
    await _firstCheck(tester);
    expect(h.service.checks.single.$1, 'android');
    expect(_key('update-banner'), findsOneWidget);
    expect(
      find.descendant(of: _key('update-banner'), matching: find.text('Update')),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text('Download'),
      ),
      findsNothing,
    );
    expect(_key('nav-badge-2'), findsWidgets);
    await h.close(tester);
  });

  testWidgets('Android from the APK: "Update" downloads the APK into the '
      'update folder with progress, hands exactly that file to the system '
      'installer, and the update stays offered', (tester) async {
    final service = FakeUpdateService()
      ..answer = _apk120
      ..progressSteps = const [1500]
      ..downloadGate = Completer();
    final h = await _pump(
      tester,
      mode: UpdateMode.systemInstall,
      desktop: false,
      android: true,
      size: const Size(390, 2400),
      service: service,
    );
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    final expected =
        '${_downloads.path}${Platform.pathSeparator}FerryBeam-1.2.0.apk';
    expect(service.downloads.single, (_apk120, expected));
    expect(h.updates.installerPath(_apk120), expected);
    expect(find.text('Downloading update… 50%'), findsOneWidget);
    expect(_key('update-banner-progress'), findsOneWidget);
    expect(_key('update-banner-action'), findsNothing);

    // A second tap while it downloads starts nothing.
    await h.updates.startUpdate();
    expect(service.downloads, hasLength(1));
    expect(h.platform.installedUpdates, isEmpty);

    service.downloadGate!.complete();
    service.downloadGate = null;
    await tester.pump();
    await tester.pump();
    expect(h.platform.installedUpdates, [expected]);
    expect(h.platform.openedUrls, isEmpty);
    // The system asks the user now; nothing here waits for it.
    expect(h.updates.phase, UpdatePhase.idle);
    expect(h.updates.progress, isNull);
    expect(_key('update-banner'), findsOneWidget);
    expect(find.text('FerryBeam 1.2.0 is available.'), findsOneWidget);
    expect(
      find.descendant(of: _key('update-banner'), matching: find.text('Update')),
      findsOneWidget,
    );
    expect(
      find.text('Installing. FerryBeam will reopen by itself.'),
      findsNothing,
    );
    // No "the installer did not close the app" on Android.
    await tester.pump(const Duration(minutes: 3));
    expect(h.updates.phase, UpdatePhase.idle);

    // About shows the same.
    await _openSettings(tester);
    await _toAbout(tester, 'update-available-row');
    expect(find.text('Version 1.2.0 is available'), findsOneWidget);
    expect(
      find.descendant(
        of: _key('update-about-action'),
        matching: find.text('Update'),
      ),
      findsOneWidget,
    );
    await h.close(tester);
  });

  testWidgets('Android from the APK: "Update" again (the user said no) hands '
      'the same file over without downloading it again', (tester) async {
    final service = FakeUpdateService()..answer = _apk120;
    final h = await _pump(
      tester,
      mode: UpdateMode.systemInstall,
      desktop: false,
      android: true,
      size: const Size(390, 2400),
      service: service,
    );
    await _firstCheck(tester);
    final path = h.updates.installerPath(_apk120);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(service.downloads, hasLength(1));
    expect(h.platform.installedUpdates, [path, path]);
    expect(h.updates.phase, UpdatePhase.idle);

    // The file went (the system cleared the cache): downloaded again.
    File(path).deleteSync();
    await h.updates.startUpdate();
    await tester.pump();
    expect(service.downloads, hasLength(2));
    expect(h.platform.installedUpdates, [path, path, path]);
    await h.close(tester);
  });

  testWidgets('Android from the APK: when the system installer cannot be '
      'started, the APK opens in the browser', (tester) async {
    final service = FakeUpdateService()..answer = _apk120;
    final h = await _pump(
      tester,
      mode: UpdateMode.systemInstall,
      desktop: false,
      android: true,
      size: const Size(390, 2400),
      service: service,
    );
    h.platform.installError = PlatformException(code: 'no_installer');
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(service.downloads, hasLength(1));
    expect(h.platform.installedUpdates, isEmpty);
    expect(h.platform.openedUrls, [_apk120.url]);
    expect(h.updates.phase, UpdatePhase.idle);
    expect(_key('update-banner'), findsOneWidget);
    expect(
      find.text('The update didn’t finish. Please try again later.'),
      findsNothing,
    );
    await h.close(tester);
  });

  testWidgets('Android from the APK: a failed download says so and can be '
      'tried again', (tester) async {
    final service = FakeUpdateService()
      ..answer = _apk120
      ..downloadError = const UpdateFailure('bad_package', 'hash');
    final h = await _pump(
      tester,
      mode: UpdateMode.systemInstall,
      desktop: false,
      android: true,
      size: const Size(390, 2400),
      service: service,
    );
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(h.updates.phase, UpdatePhase.failed);
    expect(
      find.text('The update didn’t finish. Please try again later.'),
      findsOneWidget,
    );
    expect(h.platform.installedUpdates, isEmpty);
    expect(h.platform.openedUrls, isEmpty);

    service.downloadError = null;
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text('Try again'),
      ),
      findsOneWidget,
    );
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(service.downloads, hasLength(2));
    expect(h.platform.installedUpdates, [h.updates.installerPath(_apk120)]);
    expect(h.updates.phase, UpdatePhase.idle);
    await h.close(tester);
  });

  testWidgets('one conversation (one other device): the banner is there too', (
    tester,
  ) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      others: 1,
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    expect(_key('update-banner'), findsOneWidget);
    await h.close(tester);
  });

  testWidgets('"Later" remembers the version: banner and badge go, About '
      'keeps it, a later version shows again', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-later'));
    await tester.pump();
    expect(_key('update-banner'), findsNothing);
    expect(_key('nav-badge-2'), findsNothing);
    expect(h.controller.uiPrefs.dismissedUpdate, '1.2.0');

    await _openSettings(tester);
    await _toAbout(tester, 'update-available-row');
    expect(find.text('Version 1.2.0 is available'), findsOneWidget);
    expect(_key('update-about-action'), findsOneWidget);

    // The next day's check finds the same version: still closed.
    await tester.pump(const Duration(hours: 24));
    await tester.pump();
    expect(h.service.checks, hasLength(2));
    expect(h.updates.bannerVisible, isFalse);

    // And then a later one.
    h.service.answer = _v130;
    await tester.pump(const Duration(hours: 24));
    await tester.pump();
    expect(h.service.checks, hasLength(3));
    expect(h.updates.bannerVisible, isTrue);
    expect(_key('nav-badge-2'), findsOneWidget);
    expect(find.text('Version 1.3.0 is available'), findsOneWidget);
    await h.close(tester);
  });

  testWidgets('automatic checks off: they run, but an ordinary update they '
      'find is not shown; "Check for updates" under About still works', (
    tester,
  ) async {
    final service = FakeUpdateService()..answer = _dmg120;
    final h = await _pump(
      tester,
      mode: UpdateMode.download,
      mac: true,
      service: service,
      uiPrefs: const UiPrefs(autoUpdateCheck: false),
    );
    await _firstCheck(tester);
    expect(service.checks, [('macos', '1.1.0')]);
    expect(h.updates.available, _dmg120);
    expect(h.updates.offered, isNull);
    expect(_key('update-banner'), findsNothing);
    expect(_key('nav-badge-2'), findsNothing);
    await tester.pump(const Duration(hours: 25));
    expect(service.checks, hasLength(2));
    expect(_key('update-banner'), findsNothing);
    service.answer = null;

    await _openSettings(tester);
    await _toAbout(tester, 'update-check-row');
    service.checkGate = Completer();
    await tester.tap(_key('update-check-row'));
    await tester.pump();
    expect(find.text('Checking…'), findsOneWidget);
    service.checkGate!.complete();
    service.checkGate = null;
    await tester.pump();
    await tester.pump();
    expect(service.checks, hasLength(3));
    expect(find.text('FerryBeam is up to date.'), findsOneWidget);

    // No network: one line saying so, and it can be tried again.
    service.checkError = const UpdateFailure('network', 'offline');
    await tester.tap(_key('update-check-row'));
    await tester.pump();
    await tester.pump();
    expect(
      find.text(
        'Couldn’t check for updates. Check your connection and try again.',
      ),
      findsOneWidget,
    );

    // A newer version found by hand: the row offers it.
    service
      ..checkError = null
      ..answer = _v120;
    await tester.tap(_key('update-check-row'));
    await tester.pump();
    await tester.pump();
    expect(find.text('Version 1.2.0 is available'), findsOneWidget);
    await tester.tap(_key('update-about-action'));
    await tester.pump();
    expect(h.platform.openedUrls, [_v120.url]);
    // Found by hand, it shows; the next automatic check of the same version
    // keeps it.
    expect(h.updates.bannerVisible, isTrue);
    final checked = service.checks.length;
    await tester.pump(const Duration(hours: 25));
    await tester.pump();
    expect(service.checks.length, greaterThan(checked));
    expect(h.updates.bannerVisible, isTrue);
    await h.close(tester);
  });

  testWidgets('a failed automatic check shows nothing', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()
        ..checkError = const UpdateFailure('network', 'offline'),
    );
    await _firstCheck(tester);
    expect(h.service.checks, hasLength(1));
    expect(_key('update-banner'), findsNothing);
    expect(h.updates.lastCheck, UpdateCheckResult.none);
    expect(h.updates.phase, UpdatePhase.idle);
    await h.close(tester);
  });

  testWidgets('back in front: checks again once the last check is 4 hours '
      'old', (tester) async {
    var now = DateTime(2026, 12, 16, 9);
    final h = await _pump(
      tester,
      mode: UpdateMode.download,
      mac: true,
      clock: () => now,
    );
    // Before the first check of the run: it comes by itself.
    await _refocus(tester);
    expect(h.service.checks, isEmpty);
    await _firstCheck(tester);
    expect(h.service.checks, hasLength(1));

    now = now.add(const Duration(hours: 3, minutes: 59));
    await _refocus(tester);
    expect(h.service.checks, hasLength(1));

    // Published meanwhile: the banner shows without waiting for the next
    // daily check.
    h.service.answer = _dmg120;
    now = now.add(const Duration(minutes: 1));
    await _refocus(tester);
    expect(h.service.checks, hasLength(2));
    expect(_key('update-banner'), findsOneWidget);

    // Counted from that check, and a failed one counts too.
    await _refocus(tester);
    expect(h.service.checks, hasLength(2));
    h.service.checkError = const UpdateFailure('network', 'offline');
    now = now.add(const Duration(hours: 4));
    await _refocus(tester);
    await _refocus(tester);
    expect(h.service.checks, hasLength(3));
    expect(_key('update-banner'), findsOneWidget);

    // The clock was set back: the age is unknown, so it checks.
    now = now.subtract(const Duration(days: 2));
    await _refocus(tester);
    expect(h.service.checks, hasLength(4));
    await h.close(tester);
  });

  testWidgets('no updates here (Google Play): no check, nothing anywhere', (
    tester,
  ) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.none,
      desktop: false,
      android: true,
      size: const Size(390, 2400),
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    await tester.pump(const Duration(hours: 25));
    expect(h.service.checks, isEmpty);
    expect(_key('update-banner'), findsNothing);
    expect(_key('nav-badge-2'), findsNothing);
    await h.updates.checkNow();
    expect(h.service.checks, isEmpty);

    await _openSettings(tester);
    expect(_key('update-check-row'), findsNothing);
    expect(_key('update-available-row'), findsNothing);
    await tester.ensureVisible(_key('open-advanced'));
    await tester.tap(_key('open-advanced'));
    await tester.pumpAndSettle();
    expect(_key('auto-update-row'), findsNothing);
    await h.close(tester);
  });

  testWidgets('iPhone: the App Store has a newer version: banner, badge and '
      'About say "Update", which opens the App Store page', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.store,
      desktop: false,
      ios: true,
      size: const Size(390, 2400),
      service: FakeUpdateService()..answer = _store12,
    );
    expect(h.service.checks, isEmpty, reason: 'not before 15 seconds');
    await _firstCheck(tester);
    expect(h.service.checks, [('ios', '1.1.0')]);
    expect(h.updates.supported, isTrue);
    expect(_key('update-banner'), findsOneWidget);
    expect(find.text('FerryBeam 1.2 is available.'), findsOneWidget);
    expect(
      find.descendant(of: _key('update-banner'), matching: find.text('Update')),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text('Download'),
      ),
      findsNothing,
    );
    expect(_key('nav-badge-2'), findsWidgets);

    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    expect(h.platform.openedUrls, [_store12.url]);
    expect(h.service.downloads, isEmpty);
    expect(h.platform.installedUpdates, isEmpty);
    // Nothing to wait for: the banner stays as it was.
    expect(h.updates.phase, UpdatePhase.idle);
    expect(_key('update-banner'), findsOneWidget);

    await _openSettings(tester);
    await _toAbout(tester, 'update-available-row');
    expect(find.text('Version 1.2 is available'), findsOneWidget);
    expect(
      find.descendant(
        of: _key('update-about-action'),
        matching: find.text('Update'),
      ),
      findsOneWidget,
    );
    await tester.tap(_key('update-about-action'));
    await tester.pump();
    expect(h.platform.openedUrls, [_store12.url, _store12.url]);
    expect(h.service.downloads, isEmpty);
    await h.close(tester);
  });

  testWidgets('iPhone: "Later" hides banner and badge until a later store '
      'version; About keeps it; the switch is in Advanced settings', (
    tester,
  ) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.store,
      desktop: false,
      ios: true,
      size: const Size(390, 2400),
      service: FakeUpdateService()..answer = _store12,
    );
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-later'));
    await tester.pump();
    expect(_key('update-banner'), findsNothing);
    expect(_key('nav-badge-2'), findsNothing);
    expect(h.controller.uiPrefs.dismissedUpdate, '1.2');

    // The store's 1.2.0 is the same version as 1.2: still closed.
    h.service.answer = const AppUpdate(
      version: '1.2.0',
      url: 'https://apps.apple.com/app/id6838398416',
      sha256: '',
      size: 0,
    );
    await tester.pump(const Duration(hours: 24));
    await tester.pump();
    expect(h.service.checks, hasLength(2));
    expect(h.updates.bannerVisible, isFalse);

    // A later one shows again.
    h.service.answer = const AppUpdate(
      version: '1.3',
      url: 'https://apps.apple.com/app/id6838398416',
      sha256: '',
      size: 0,
    );
    await tester.pump(const Duration(hours: 24));
    await tester.pump();
    expect(h.updates.bannerVisible, isTrue);
    expect(_key('update-banner'), findsOneWidget);
    expect(_key('nav-badge-2'), findsWidgets);

    await _openSettings(tester);
    await _toAbout(tester, 'update-available-row');
    expect(find.text('Version 1.3 is available'), findsOneWidget);
    await tester.ensureVisible(_key('open-advanced'));
    await tester.tap(_key('open-advanced'));
    await tester.pumpAndSettle();
    expect(_key('auto-update-row'), findsOneWidget);
    await h.close(tester);
  });

  testWidgets('iPhone: the newest version already: nothing on screen, About '
      'can check', (tester) async {
    final service = FakeUpdateService();
    final h = await _pump(
      tester,
      mode: UpdateMode.store,
      desktop: false,
      ios: true,
      size: const Size(390, 2400),
      service: service,
    );
    await _firstCheck(tester);
    expect(service.checks, [('ios', '1.1.0')]);
    expect(_key('update-banner'), findsNothing);
    expect(_key('nav-badge-2'), findsNothing);

    await _openSettings(tester);
    await _toAbout(tester, 'update-check-row');
    await tester.tap(_key('update-check-row'));
    await tester.pump();
    await tester.pump();
    expect(service.checks, hasLength(2));
    expect(find.text('FerryBeam is up to date.'), findsOneWidget);
    expect(h.platform.openedUrls, isEmpty);
    await h.close(tester);
  });

  testWidgets('Windows with the installer: download with progress, then the '
      'installer runs', (tester) async {
    final service = FakeUpdateService()
      ..answer = _v120
      ..progressSteps = const [500]
      ..downloadGate = Completer();
    final h = await _pump(tester, mode: UpdateMode.install, service: service);
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    final expected =
        '${_downloads.path}${Platform.pathSeparator}FerryBeam-1.2.0-Setup.exe';
    expect(service.downloads.single.$2, expected);
    expect(h.updates.installerPath(_v120), expected);
    expect(find.text('Downloading update… 50%'), findsOneWidget);
    expect(_key('update-banner-progress'), findsOneWidget);
    expect(_key('update-banner-action'), findsNothing);

    // A second tap (or About's button) starts no second download.
    await h.updates.startUpdate();
    expect(service.downloads, hasLength(1));
    expect(h.platform.installedUpdates, isEmpty);
    // No check while it downloads.
    await tester.pump(const Duration(hours: 24));
    expect(service.checks, hasLength(1));

    service.downloadGate!.complete();
    await tester.pump();
    await tester.pump();
    expect(h.platform.installedUpdates, [expected]);
    expect(h.updates.phase, UpdatePhase.installing);
    expect(
      find.text('Installing. FerryBeam will reopen by itself.'),
      findsOneWidget,
    );
    await h.close(tester);
  });

  testWidgets('a failed download says so and can be tried again', (
    tester,
  ) async {
    final service = FakeUpdateService()
      ..answer = _v120
      ..downloadError = const UpdateFailure('bad_package', 'hash');
    final h = await _pump(tester, mode: UpdateMode.install, service: service);
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(h.updates.phase, UpdatePhase.failed);
    expect(
      find.text('The update didn’t finish. Please try again later.'),
      findsOneWidget,
    );
    expect(h.platform.installedUpdates, isEmpty);

    service.downloadError = null;
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text('Try again'),
      ),
      findsOneWidget,
    );
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(service.downloads, hasLength(2));
    expect(h.platform.installedUpdates, hasLength(1));
    await h.close(tester);
  });

  testWidgets('an installer that never closes the app counts as failed', (
    tester,
  ) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    await h.updates.startUpdate();
    await tester.pump();
    expect(h.updates.phase, UpdatePhase.installing);
    await tester.pump(const Duration(minutes: 3));
    expect(h.updates.phase, UpdatePhase.failed);

    // And an installer that cannot be started at all.
    h.platform.installError = const ProcessException('setup', []);
    await h.updates.startUpdate();
    await tester.pump();
    expect(h.updates.phase, UpdatePhase.failed);
    await h.close(tester);
  });

  testWidgets('"Download": the package in the browser; the portable zip for '
      'a Windows copy without the installer', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.download,
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    expect(h.platform.openedUrls, [_v120.portableUrl]);
    expect(h.service.downloads, isEmpty);
    expect(h.platform.installedUpdates, isEmpty);
    // Nothing to wait for: the banner stays as it was.
    expect(h.updates.phase, UpdatePhase.idle);
    await h.close(tester);
  });

  testWidgets('"Download" on a Mac: the package itself', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.download,
      mac: true,
      service: FakeUpdateService()..answer = _v120,
    );
    await _firstCheck(tester);
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text('Download'),
      ),
      findsOneWidget,
    );
    await h.updates.startUpdate();
    expect(h.platform.openedUrls, [_v120.url]);
    expect(h.service.downloads, isEmpty);
    await h.close(tester);
  });

  testWidgets('Linux: the check asks for the package this copy was '
      'installed from; "Download" opens it in the browser', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.download,
      linuxPackage: 'deb',
      service: FakeUpdateService()..answer = _deb120,
    );
    await _firstCheck(tester);
    expect(h.service.checks, [('linux', '1.1.0')]);
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text('Download'),
      ),
      findsOneWidget,
    );
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    expect(h.platform.openedUrls, [_deb120.url]);
    expect(h.service.downloads, isEmpty);
    expect(h.platform.installedUpdates, isEmpty);
    expect(h.updates.phase, UpdatePhase.idle);
    await h.close(tester);
  });

  for (final (package, abi, name) in [
    ('rpm', Abi.linuxX64, 'linux-rpm'),
    ('tar', Abi.linuxX64, 'linux-tar'),
    ('', Abi.linuxX64, 'linux-tar'),
    ('deb', Abi.linuxArm64, 'linux-arm64'),
    ('rpm', Abi.linuxArm64, 'linux-arm64-rpm'),
    ('tar', Abi.linuxArm64, 'linux-arm64-tar'),
  ]) {
    testWidgets('Linux: a $abi copy from "$package" checks "$name"', (
      tester,
    ) async {
      final h = await _pump(
        tester,
        mode: UpdateMode.download,
        linuxPackage: package,
        abi: abi,
      );
      await _firstCheck(tester);
      expect(h.service.checks, [(name, '1.1.0')]);
      await h.close(tester);
    });
  }

  Future<_H> pumpSparkle(WidgetTester tester, {String? feed}) => _pump(
    tester,
    mode: UpdateMode.sparkle,
    mac: true,
    size: const Size(1200, 2400),
    sparkleFeedUrl: feed,
    service: FakeUpdateService()..answer = _dmg120,
  );

  testWidgets('Mac with Sparkle: "Update" on the banner and under About '
      'hands over to Sparkle with no feed of its own; nothing shows here', (
    tester,
  ) async {
    final h = await pumpSparkle(tester);
    await _firstCheck(tester);
    expect(h.service.checks, [('macos', '1.1.0')]);
    expect(
      find.descendant(of: _key('update-banner'), matching: find.text('Update')),
      findsOneWidget,
    );
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(h.platform.appUpdates, [null]);
    expect(h.platform.openedUrls, isEmpty);
    expect(h.service.downloads, isEmpty);
    expect(h.platform.installedUpdates, isEmpty);
    expect(h.updates.phase, UpdatePhase.idle);
    expect(_key('update-banner'), findsOneWidget);

    await _openSettings(tester);
    await _toAbout(tester, 'update-available-row');
    expect(
      find.descendant(
        of: _key('update-about-action'),
        matching: find.text('Update'),
      ),
      findsOneWidget,
    );
    await tester.tap(_key('update-about-action'));
    await tester.pump();
    await tester.pump();
    expect(h.platform.appUpdates, [null, null]);
    await h.close(tester);
  });

  testWidgets('Mac with Sparkle: a test build hands over the feed next to '
      'its manifest', (tester) async {
    const source = UpdateSource(
      manifestUrl: 'http://127.0.0.1:8123/latest.json',
      publicKeyPem: '',
    );
    expect(source.sparkleFeedUrl, 'http://127.0.0.1:8123/macos/appcast.xml');
    expect(
      const UpdateSource(
        manifestUrl: 'https://example.test/updates/latest.json?x=1',
        publicKeyPem: '',
      ).sparkleFeedUrl,
      'https://example.test/updates/macos/appcast.xml',
    );
    final h = await pumpSparkle(tester, feed: source.sparkleFeedUrl);
    await _firstCheck(tester);
    await h.updates.startUpdate();
    expect(h.platform.appUpdates, ['http://127.0.0.1:8123/macos/appcast.xml']);
    await h.close(tester);
  });

  for (final outcome in [
    AppUpdaterOutcome.notFound,
    AppUpdaterOutcome.failed,
    null,
  ]) {
    testWidgets('Mac with Sparkle: ${outcome?.name ?? 'an error'} opens the '
        'package in the browser', (tester) async {
      final h = await pumpSparkle(tester);
      if (outcome == null) {
        h.platform.appUpdateError = PlatformException(code: 'gone');
      } else {
        h.platform.appUpdateOutcome = outcome;
      }
      await _firstCheck(tester);
      await h.updates.startUpdate();
      expect(h.platform.appUpdates, hasLength(1));
      expect(h.platform.openedUrls, [_dmg120.url]);
      expect(h.updates.phase, UpdatePhase.idle);
      expect(_key('update-banner'), findsOneWidget);
      await h.close(tester);
    });
  }

  for (final outcome in [
    AppUpdaterOutcome.finished,
    AppUpdaterOutcome.cancelled,
  ]) {
    testWidgets('Mac with Sparkle: ${outcome.name} leaves the update '
        'offered and opens nothing', (tester) async {
      final h = await pumpSparkle(tester);
      h.platform.appUpdateOutcome = outcome;
      await _firstCheck(tester);
      await h.updates.startUpdate();
      expect(h.platform.appUpdates, hasLength(1));
      expect(h.platform.openedUrls, isEmpty);
      expect(h.updates.phase, UpdatePhase.idle);
      expect(_key('update-banner'), findsOneWidget);
      // And it can be handed over again.
      await h.updates.startUpdate();
      expect(h.platform.appUpdates, hasLength(2));
      await h.close(tester);
    });
  }

  testWidgets('Mac with Sparkle: "Update" again while Sparkle runs starts no '
      'second update; only the first outcome counts', (tester) async {
    final h = await pumpSparkle(tester);
    h.platform
      ..appUpdateGate = Completer()
      ..appUpdateOutcome = AppUpdaterOutcome.notFound;
    await _firstCheck(tester);
    final first = h.updates.startUpdate();
    await tester.pump();
    // The second call only joins (the native side brings Sparkle's window
    // forward) and returns at once.
    await h.updates.startUpdate();
    await h.updates.startUpdate();
    expect(h.platform.appUpdates, hasLength(3));
    expect(h.platform.openedUrls, isEmpty);
    h.platform.appUpdateGate!.complete();
    await first;
    await tester.pump();
    expect(h.platform.openedUrls, [_dmg120.url]);

    // Once it ended, a click hands over afresh.
    h.platform
      ..appUpdateGate = null
      ..appUpdateOutcome = AppUpdaterOutcome.finished;
    await h.updates.startUpdate();
    expect(h.platform.appUpdates, hasLength(4));
    expect(h.platform.openedUrls, [_dmg120.url]);
    await h.close(tester);
  });

  test('the Sparkle key in Info.plist is the update signing key', () {
    // ../crates/ferrybeam-api/update-signing.pub.pem: SubjectPublicKeyInfo
    // (DER) whose last 32 bytes are the raw Ed25519 key, which Sparkle's
    // SUPublicEDKey holds in base64.
    final pem = File('../crates/ferrybeam-api/update-signing.pub.pem')
        .readAsStringSync();
    final body = pem
        .split('\n')
        .where((l) => l.isNotEmpty && !l.startsWith('-----'))
        .join();
    final der = base64.decode(body);
    expect(der, hasLength(44));
    final key = base64.encode(der.sublist(der.length - 32));

    final plist = File('macos/Runner/Info.plist').readAsStringSync();
    final match = RegExp(r'<key>SUPublicEDKey</key>\s*<string>([^<]*)</string>')
        .firstMatch(plist);
    expect(match, isNotNull);
    expect(match!.group(1), key);
  });

  testWidgets('an important update: the banner says so, has no "Later", and '
      'shows although "Later" was pressed for that version', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()..answer = _v120important,
      uiPrefs: const UiPrefs(dismissedUpdate: '1.2.0'),
    );
    await _firstCheck(tester);
    expect(h.updates.urgency, UpdateUrgency.important);
    expect(_key('update-banner'), findsOneWidget);
    expect(
      find.text('Important update: FerryBeam 1.2.0 is available.'),
      findsOneWidget,
    );
    expect(_key('update-banner-later'), findsNothing);
    expect(_key('nav-badge-2'), findsOneWidget);
    // Nothing closes it.
    h.updates.dismiss();
    await tester.pump();
    expect(_key('update-banner'), findsOneWidget);
    // Important is not required: sending works.
    expect(h.updates.sendingBlocked, isFalse);
    expect(_key('composer-update-required'), findsNothing);
    // Kept for the next start of this version.
    expect(
      h.controller.uiPrefs.urgentUpdate,
      const UrgentUpdate(
        appVersion: '1.1.0',
        version: '1.2.0',
        urgency: UpdateUrgency.important,
      ),
    );
    await h.close(tester);
  });

  testWidgets('"What’s new": the notes in the app’s language as plain '
      'selectable text, on the banner and under About', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()..answer = _v120important,
    );
    await _firstCheck(tester);
    await tester.tap(_key('update-banner-notes'));
    await tester.pumpAndSettle();
    expect(find.text('What’s new in 1.2.0'), findsOneWidget);
    final text = tester.widget<SelectableText>(_key('update-notes-text'));
    expect(text.data, '• Faster sending\n• See https://example.com');
    await tester.tap(_key('update-notes-close'));
    await tester.pumpAndSettle();
    expect(_key('update-notes'), findsNothing);

    await _openSettings(tester);
    await _toAbout(tester, 'update-notes-row');
    await tester.tap(_key('update-notes-row'));
    await tester.pumpAndSettle();
    expect(find.text('What’s new in 1.2.0'), findsOneWidget);
    await tester.tap(_key('update-notes-close'));
    await tester.pumpAndSettle();
    await h.close(tester);
  });

  for (final (notes, shown) in [
    ({'en': 'E', 'zh': 'Z', 'zh-hant': 'T'}, 'T'),
    // None in Traditional Chinese: English, never Simplified.
    ({'en': 'E', 'zh': 'Z'}, 'E'),
  ]) {
    testWidgets('"What’s new" in Traditional Chinese: ${notes.keys}', (
      tester,
    ) async {
      final h = await _pump(
        tester,
        mode: UpdateMode.install,
        locale: const Locale.fromSubtags(
          languageCode: 'zh',
          scriptCode: 'Hant',
        ),
        service: FakeUpdateService()
          ..answer = AppUpdate(
            version: '1.2.0',
            url: 'https://ferrybeam.com/download/windows/FerryBeam-Setup.exe',
            sha256: 'ab',
            size: 1000,
            notes: notes,
            urgency: UpdateUrgency.important,
          ),
      );
      await _firstCheck(tester);
      await tester.tap(_key('update-banner-notes'));
      await tester.pumpAndSettle();
      expect(find.text('1.2.0 更新內容'), findsOneWidget);
      expect(
        tester.widget<SelectableText>(_key('update-notes-text')).data,
        shown,
      );
      await tester.tap(_key('update-notes-close'));
      await tester.pumpAndSettle();
      await h.close(tester);
    });
  }

  testWidgets('no notes in the app’s language nor in English: no "What’s '
      'new"', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()
        ..answer = const AppUpdate(
          version: '1.2.0',
          url: 'https://ferrybeam.com/download/windows/FerryBeam-Setup.exe',
          sha256: 'ab',
          size: 1000,
          notes: {'zh': '• 只有中文'},
        ),
    );
    await _firstCheck(tester);
    expect(_key('update-banner'), findsOneWidget);
    expect(_key('update-banner-notes'), findsNothing);
    await _openSettings(tester);
    await _toAbout(tester, 'update-available-row');
    expect(_key('update-notes-row'), findsNothing);
    await h.close(tester);
  });

  test('notes: the app’s language, else English, else none', () {
    const both = AppUpdate(
      version: '1.2.0',
      url: 'https://x',
      sha256: '',
      size: 0,
      notes: {'en': 'E', 'zh': 'Z'},
    );
    expect(both.notesIn('zh'), 'Z');
    expect(both.notesIn('en'), 'E');
    expect(both.notesIn('ja'), 'E');
    expect(both.notesIn('zh-hant'), 'E');
    expect(both.notesIn('fr'), 'E');
    const traditional = AppUpdate(
      version: '1.2.0',
      url: 'https://x',
      sha256: '',
      size: 0,
      notes: {'en': 'E', 'zh': 'Z', 'zh-hant': 'T'},
    );
    expect(traditional.notesIn('zh-hant'), 'T');
    expect(traditional.notesIn('zh'), 'Z');
    const onlyZh = AppUpdate(
      version: '1.2.0',
      url: 'https://x',
      sha256: '',
      size: 0,
      notes: {'zh': 'Z'},
    );
    expect(onlyZh.notesIn('zh'), 'Z');
    expect(onlyZh.notesIn('en'), isNull);
    expect(_v120.notesIn('en'), isNull);
  });

  test('the bridge’s notes and urgency reach the app', () {
    AppUpdate map(FbUrgency urgency) => RustUpdateService.fromBridge(
      FbUpdate(
        version: '1.2.0',
        url: 'https://dl.ferrybeam.com/x.exe',
        sha256: 'ab',
        size: BigInt.from(10),
        notes: const [
          FbReleaseNotes(language: 'en', text: '• One'),
          FbReleaseNotes(language: 'zh', text: '• 一'),
        ],
        urgency: urgency,
      ),
    );
    expect(map(FbUrgency.normal).urgency, UpdateUrgency.normal);
    expect(map(FbUrgency.important).urgency, UpdateUrgency.important);
    expect(map(FbUrgency.required_).urgency, UpdateUrgency.required);
    expect(map(FbUrgency.normal).notes, {'en': '• One', 'zh': '• 一'});
  });

  testWidgets('automatic checks off: an important update they find is '
      'shown', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()..answer = _v120important,
      uiPrefs: const UiPrefs(autoUpdateCheck: false),
    );
    await _firstCheck(tester);
    expect(_key('update-banner'), findsOneWidget);
    expect(
      find.text('Important update: FerryBeam 1.2.0 is available.'),
      findsOneWidget,
    );
    expect(_key('nav-badge-2'), findsOneWidget);
    await h.close(tester);
  });

  testWidgets('a required update: sending is refused at the one central '
      'place, the send box gives way to a notice', (tester) async {
    final service = FakeUpdateService()..answer = _v120required;
    final h = await _pump(tester, mode: UpdateMode.install, service: service);
    await _firstCheck(tester);
    expect(h.updates.sendingBlocked, isTrue);
    expect(_key('composer-update-required'), findsOneWidget);
    expect(
      find.text(
        'This version of FerryBeam can no longer send. Update to keep '
        'sending.',
      ),
      findsOneWidget,
    );
    expect(find.byType(TextField), findsNothing);
    expect(_key('update-banner-later'), findsNothing);

    final before = (await h.backend.timeline(Scope.everything)).length;
    Matcher refused() => throwsA(
      isA<BackendException>().having((e) => e.code, 'code', 'update_required'),
    );
    await expectLater(h.controller.sendText('hi', SendTo.all), refused());
    // Refused before anything is read: the file need not exist.
    const file = '/nowhere/a.txt';
    await expectLater(h.controller.sendFiles([file], SendTo.all), refused());
    await expectLater(
      h.controller.sendFiles([file], SendTo.all, appCopies: true),
      refused(),
    );
    expect((await h.backend.timeline(Scope.everything)).length, before);

    // The banner over the conversation has the button; the notice has none.
    expect(_key('composer-update-action'), findsNothing);
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    expect(service.downloads.single.$1, _v120required);
    await h.close(tester);
  });

  testWidgets('a required update on a phone: an open conversation has no '
      'banner, so the notice has the button', (tester) async {
    final service = FakeUpdateService()
      ..checkError = const UpdateFailure('network', 'offline');
    final h = await _pump(
      tester,
      mode: UpdateMode.systemInstall,
      desktop: false,
      android: true,
      size: const Size(375, 812),
      service: service,
      uiPrefs: const UiPrefs(urgentUpdate: _rememberedRequired),
    );
    await tester.tap(_key('conversation-all'));
    await tester.pumpAndSettle();
    expect(_key('composer-update-required'), findsOneWidget);
    expect(_key('update-banner').hitTestable(), findsNothing);

    // The check fails: said here, with "Try again".
    await tester.tap(_key('composer-update-action'));
    await tester.pump();
    await tester.pump();
    expect(
      find.descendant(
        of: _key('composer-update-required'),
        matching: find.text('Try again'),
      ),
      findsOneWidget,
    );

    service
      ..checkError = null
      ..answer = _v120required;
    await tester.tap(_key('composer-update-action'));
    await tester.pump();
    await tester.pump();
    expect(service.downloads.single.$1, _v120required);
    await h.close(tester);
  });

  for (final (size, dark) in [
    (const Size(375, 812), true),
    (const Size(375, 812), false),
    (const Size(1440, 900), true),
  ]) {
    testWidgets('a required update in Chinese, ${size.width.toInt()} wide, '
        '${dark ? 'dark' : 'light'}: banner, notice and notes fit', (
      tester,
    ) async {
      final h = await _pump(
        tester,
        mode: UpdateMode.systemInstall,
        desktop: size.width > 1000,
        android: size.width < 1000,
        size: size,
        others: 1,
        locale: const Locale('zh'),
        themeMode: dark ? ThemeMode.dark : ThemeMode.light,
        service: FakeUpdateService()
          ..answer = const AppUpdate(
            version: '1.2.0',
            url: 'https://dl.ferrybeam.com/android/FerryBeam-1.2.0.apk',
            sha256: 'ef',
            size: 3000,
            notes: {'en': '• Faster', 'zh': '• 更快\n• 更稳'},
            urgency: UpdateUrgency.required,
          ),
      );
      await _firstCheck(tester);
      expect(find.text('需要更新到 FerryBeam 1.2.0 才能继续发送。'), findsOneWidget);
      expect(_key('composer-update-required'), findsOneWidget);
      expect(find.text('当前版本的 FerryBeam 已不能发送，更新后即可继续发送。'), findsOneWidget);
      await tester.tap(_key('update-banner-notes'));
      await tester.pumpAndSettle();
      expect(find.text('1.2.0 更新内容'), findsOneWidget);
      expect(
        tester.widget<SelectableText>(_key('update-notes-text')).data,
        '• 更快\n• 更稳',
      );
      await tester.tap(_key('update-notes-close'));
      await tester.pumpAndSettle();
      await h.close(tester);
    });
  }

  testWidgets('remembered: a restart whose check fails is in the same '
      'required state from the start; "Update" checks again before anything '
      'is installed', (tester) async {
    final service = FakeUpdateService()
      ..checkError = const UpdateFailure('network', 'offline');
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: service,
      uiPrefs: const UiPrefs(urgentUpdate: _rememberedRequired),
    );
    // Before any check.
    expect(service.checks, isEmpty);
    expect(h.updates.sendingBlocked, isTrue);
    expect(_key('composer-update-required'), findsOneWidget);
    expect(
      find.text('Update to FerryBeam 1.2.0 to keep sending.'),
      findsOneWidget,
    );
    expect(_key('nav-badge-2'), findsOneWidget);
    await expectLater(
      h.controller.sendText('hi', SendTo.all),
      throwsA(isA<BackendException>()),
    );

    // The check fails: nothing changes, nothing is forgotten.
    await _firstCheck(tester);
    expect(service.checks, hasLength(1));
    expect(h.updates.sendingBlocked, isTrue);
    expect(h.controller.uiPrefs.urgentUpdate, _rememberedRequired);
    expect(_key('update-banner'), findsOneWidget);

    // "Update" with nothing but the remembered state: a fresh check first,
    // which fails too and says so; nothing is downloaded.
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(service.checks, hasLength(2));
    expect(service.downloads, isEmpty);
    expect(
      find.descendant(
        of: _key('update-banner'),
        matching: find.text(
          'Couldn’t check for updates. Check your connection and try again.',
        ),
      ),
      findsOneWidget,
    );

    // Back online: "Try again" checks, then downloads what that check
    // found.
    service
      ..checkError = null
      ..answer = _v120required;
    await tester.tap(_key('update-banner-action'));
    await tester.pump();
    await tester.pump();
    expect(service.checks, hasLength(3));
    expect(service.downloads.single.$1, _v120required);
    await h.close(tester);
  });

  testWidgets('remembered: a successful check without urgency replaces it '
      '(the block lifts), and one that finds nothing clears it', (
    tester,
  ) async {
    final service = FakeUpdateService()..answer = _v120;
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: service,
      uiPrefs: const UiPrefs(urgentUpdate: _rememberedRequired),
    );
    expect(h.updates.sendingBlocked, isTrue);
    await _firstCheck(tester);
    expect(h.updates.urgency, UpdateUrgency.normal);
    expect(h.updates.sendingBlocked, isFalse);
    expect(h.controller.uiPrefs.urgentUpdate, isNull);
    expect(_key('composer-update-required'), findsNothing);
    expect(find.text('FerryBeam 1.2.0 is available.'), findsOneWidget);
    expect(_key('update-banner-later'), findsOneWidget);
    await h.controller.sendText('hi', SendTo.all);

    // Required again, then nothing newer at all: cleared once more.
    service.answer = _v120required;
    await tester.pump(const Duration(hours: 24));
    await tester.pump();
    expect(h.controller.uiPrefs.urgentUpdate, _rememberedRequired);
    service.answer = null;
    await tester.pump(const Duration(hours: 24));
    await tester.pump();
    expect(h.controller.uiPrefs.urgentUpdate, isNull);
    expect(h.updates.sendingBlocked, isFalse);
    expect(_key('update-banner'), findsNothing);
    await h.close(tester);
  });

  testWidgets('remembered for another app version (the user updated): '
      'ignored and cleared', (tester) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: FakeUpdateService()
        ..checkError = const UpdateFailure('network', 'offline'),
      uiPrefs: const UiPrefs(
        urgentUpdate: UrgentUpdate(
          appVersion: '1.0.0',
          version: '1.1.0',
          urgency: UpdateUrgency.required,
        ),
      ),
    );
    expect(h.updates.sendingBlocked, isFalse);
    expect(h.controller.uiPrefs.urgentUpdate, isNull);
    expect(_key('update-banner'), findsNothing);
    expect(_key('composer-update-required'), findsNothing);
    await h.close(tester);
  });

  testWidgets('Google Play: a remembered required update blocks nothing', (
    tester,
  ) async {
    final h = await _pump(
      tester,
      mode: UpdateMode.none,
      desktop: false,
      android: true,
      size: const Size(390, 2400),
      uiPrefs: const UiPrefs(urgentUpdate: _rememberedRequired),
    );
    expect(h.updates.sendingBlocked, isFalse);
    expect(_key('update-banner'), findsNothing);
    await h.close(tester);
  });

  testWidgets('Advanced settings: the switch, "Custom" and "Restore '
      'defaults"', (tester) async {
    final service = FakeUpdateService();
    final h = await _pump(
      tester,
      mode: UpdateMode.install,
      service: service,
      tab: 2,
    );
    expect(_key('advanced-custom'), findsNothing);
    await tester.ensureVisible(_key('open-advanced'));
    await tester.tap(_key('open-advanced'));
    await tester.pumpAndSettle();
    expect(find.text('Check for updates automatically'), findsOneWidget);
    expect(
      find.text('FerryBeam tells you when a new version is available.'),
      findsOneWidget,
    );
    expect(_key('advanced-reset'), findsNothing);

    await tester.tap(_key('auto-update'));
    await tester.pump();
    expect(h.controller.uiPrefs.autoUpdateCheck, isFalse);
    expect(
      find.text(
        'FerryBeam still tells you about important updates. You can also '
        'check under Settings > About.',
      ),
      findsOneWidget,
    );
    expect(tester.widget<FbSwitch>(_key('auto-update')).value, isFalse);
    expect(h.controller.advancedIsDefault, isFalse);
    // Off: the check runs all the same (for important updates).
    await tester.pump(const Duration(seconds: 20));
    expect(service.checks, hasLength(1));

    // "Restore defaults" turns it back on, without touching the servers.
    final settingsBefore = h.controller.settings;
    await tester.ensureVisible(_key('advanced-reset'));
    await tester.tap(_key('advanced-reset'));
    await tester.pump();
    await tester.pump();
    expect(h.controller.uiPrefs.autoUpdateCheck, isTrue);
    expect(h.controller.advancedIsDefault, isTrue);
    expect(identical(h.controller.settings, settingsBefore), isTrue);
    expect(find.text('Switch'), findsNothing);
    // The checks go on as they were.
    await tester.pump(const Duration(hours: 24));
    expect(service.checks, hasLength(2));

    // Back on the settings page, "Custom" follows the switch.
    await tester.tap(_key('auto-update'));
    await tester.pump();
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(_key('advanced-custom'), findsOneWidget);
    await h.close(tester);
  });

  test('earlier installers are removed when the check starts', () async {
    final leftover = File(
      '${_downloads.path}${Platform.pathSeparator}FerryBeam-1.0.0-Setup.exe',
    )..writeAsStringSync('old');
    final updates = UpdateController(
      service: FakeUpdateService(),
      platform: NoopPlatformServices(isDesktop: true)
        ..updateModeAnswer = UpdateMode.install,
      downloadRoot: _downloads.path,
    );
    await updates.start();
    expect(leftover.existsSync(), isFalse);
    expect(_downloads.existsSync(), isFalse);
    updates.dispose();
  });

  test('Android from the APK: an earlier APK is removed at start', () async {
    final leftover = File(
      '${_downloads.path}${Platform.pathSeparator}FerryBeam-1.1.0.apk',
    )..writeAsStringSync('old');
    final updates = UpdateController(
      service: FakeUpdateService(),
      platform: NoopPlatformServices(isAndroid: true)
        ..updateModeAnswer = UpdateMode.systemInstall,
      downloadRoot: _downloads.path,
    );
    await updates.start();
    expect(updates.mode, UpdateMode.systemInstall);
    expect(leftover.existsSync(), isFalse);
    expect(_downloads.existsSync(), isFalse);
    updates.dispose();
  });

  test('a version from the manifest cannot leave the download folder', () {
    final updates = UpdateController(
      service: FakeUpdateService(),
      platform: NoopPlatformServices(isDesktop: true),
      downloadRoot: _downloads.path,
    );
    final path = updates.installerPath(
      const AppUpdate(version: r'..\..\evil', url: '', sha256: '', size: 0),
    );
    expect(
      path,
      '${_downloads.path}${Platform.pathSeparator}FerryBeam-.._.._evil-Setup.exe',
    );
    updates.dispose();
  });

  test('builds for users take no other update manifest from the command '
      'line', () {
    final options = LaunchOptions.parse(const [
      '--update-url=https://example.com/manifest.json',
      '--update-key-file=key.pem',
    ]);
    expect(options.updateUrl, isNull);
    expect(options.updateKeyFile, isNull);
  });

  test('Linux: the package file and the processor name the manifest '
      'entry', () {
    const x64 = Abi.linuxX64;
    const arm64 = Abi.linuxArm64;
    expect(linuxUpdatePlatform('deb', x64), 'linux');
    expect(linuxUpdatePlatform('rpm', x64), 'linux-rpm');
    expect(linuxUpdatePlatform('tar', x64), 'linux-tar');
    expect(linuxUpdatePlatform('deb', arm64), 'linux-arm64');
    expect(linuxUpdatePlatform('rpm', arm64), 'linux-arm64-rpm');
    expect(linuxUpdatePlatform('tar', arm64), 'linux-arm64-tar');
    for (final other in [null, '', 'DEB', 'snap', 'deb rpm']) {
      expect(linuxUpdatePlatform(other, x64), 'linux-tar', reason: '$other');
      expect(
        linuxUpdatePlatform(other, arm64),
        'linux-arm64-tar',
        reason: '$other',
      );
    }
    // Any other build keeps the x86-64 entries.
    for (final abi in [Abi.linuxIA32, Abi.linuxArm, Abi.linuxRiscv64]) {
      expect(linuxUpdatePlatform('deb', abi), 'linux', reason: '$abi');
    }
  });

  test('Linux: the package file next to the program is read', () {
    final dir = _downloads.path;
    final file = File('$dir${Platform.pathSeparator}package');
    expect(readLinuxPackage(dir), '', reason: 'no file');
    for (final (text, read) in [
      ('deb\n', 'deb'),
      ('rpm', 'rpm'),
      (' tar \r\n', 'tar'),
      ('deb\nrpm\n', 'deb'),
      ('', ''),
    ]) {
      file.writeAsStringSync(text);
      expect(readLinuxPackage(dir), read, reason: text);
    }
    file.writeAsBytesSync([0xff, 0xfe, 0x00]);
    expect(readLinuxPackage(dir), '', reason: 'not text');
  });

  test('other computers keep checking "windows" and "macos"', () async {
    for (final (mac, name) in [(false, 'windows'), (true, 'macos')]) {
      final service = FakeUpdateService();
      final updates = UpdateController(
        service: service,
        platform: NoopPlatformServices(isDesktop: true, isMacOS: mac)
          ..updateModeAnswer = UpdateMode.download,
        currentVersion: '1.1.0',
        downloadRoot: _downloads.path,
      );
      await updates.start();
      await updates.checkNow();
      expect(service.checks, [(name, '1.1.0')]);
      updates.dispose();
    }
  });

  test('versions compare as numbers', () {
    expect(laterVersion('1.2.0', null), isTrue);
    expect(laterVersion('1.2.0', '1.2.0'), isFalse);
    expect(laterVersion('1.10.0', '1.9.0'), isTrue);
    expect(laterVersion('1.2', '1.2.0'), isFalse);
    expect(laterVersion('1.2.1', '1.2'), isTrue);
    expect(laterVersion('1.1.9', '1.2.0'), isFalse);
    expect(laterVersion('1.2.0-beta', '1.2.0'), isTrue);
  });

  test('openUrl takes https addresses only', () async {
    final platform = NoopPlatformServices();
    for (final bad in [
      'http://ferrybeam.com/x',
      'file:///C:/Windows/System32/calc.exe',
      'https://user@ferrybeam.com/',
      'ferrybeam.com',
      '',
    ]) {
      await expectLater(platform.openUrl(bad), throwsArgumentError);
    }
    await platform.openUrl('https://ferrybeam.com/download/');
    expect(platform.openedUrls, ['https://ferrybeam.com/download/']);
  });
}
