// Renders the settings page's relay section to PNG files with the real
// fonts, over the fake backend. Used instead of tool/shots.ps1 while the
// Windows build cannot be rebuilt (the core library does not compile).
//
//   $env:FB_SHOTS = "1"; flutter test test\screenshots_relay_test.dart
//
// Output: docs/screenshots/relay-*.png. Skipped unless FB_SHOTS is set.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

final _enabled = Platform.environment['FB_SHOTS'] != null;

Future<void> _loadFont(String family, List<String> paths) async {
  final loader = FontLoader(family);
  for (final path in paths) {
    final bytes = File(path).readAsBytesSync();
    loader.addFont(Future.value(ByteData.sublistView(bytes)));
  }
  await loader.load();
}

Future<void> _loadFonts() async {
  await _loadFont('Atkinson Hyperlegible Next', [
    'assets/fonts/AtkinsonHyperlegibleNext.ttf',
  ]);
  await _loadFont('Atkinson Hyperlegible Mono', [
    'assets/fonts/AtkinsonHyperlegibleMono.ttf',
  ]);
  // CJK fallback named in FbType.fallback.
  if (File(r'C:\Windows\Fonts\msyh.ttc').existsSync()) {
    await _loadFont('Microsoft YaHei UI', [r'C:\Windows\Fonts\msyh.ttc']);
  }
  final flutterRoot =
      Platform.environment['FLUTTER_ROOT'] ??
      File(Platform.resolvedExecutable).parent.parent.parent.parent.parent.path;
  final icons =
      '$flutterRoot/bin/cache/artifacts/material_fonts/materialicons-regular.otf';
  if (File(icons).existsSync()) {
    await _loadFont('MaterialIcons', [icons]);
    await _loadFont('packages/material_ui/MaterialIcons', [icons]);
  }
}

Future<void> _shoot(
  WidgetTester tester, {
  required String name,
  required Size size,
  required String locale,
  required ThemeMode theme,
  int tab = 0,
  String? open,
  Future<void> Function(WidgetTester tester, FakeBackend backend)? act,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  final backend = FakeBackend(autoSimulate: false, chinese: locale == 'zh');
  final controller = AppController(backend);
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: NoopPlatformServices(
        isDesktop: size.width > 700,
        isAndroid: size.width <= 700,
      ),
      options: LaunchOptions(
        locale: Locale(locale),
        themeMode: theme,
        tab: tab,
        open: open,
      ),
    ),
  );
  await tester.runAsync(
    () => controller.init(
      NodeConfig(
        dataDir: '',
        deviceName: locale == 'zh' ? '书房电脑' : 'Desk PC',
        platform: DevicePlatform.windows,
      ),
    ),
  );
  await tester.pump();
  if (act != null) await act(tester, backend);
  for (var i = 0; i < 6; i++) {
    await tester.pump(const Duration(milliseconds: 200));
  }

  final boundary = tester.renderObject<RenderRepaintBoundary>(
    find.byType(RepaintBoundary).first,
  );
  await tester.runAsync(() async {
    final image = await boundary.toImage();
    final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    final file = File('docs/screenshots/$name.png');
    await file.parent.create(recursive: true);
    await file.writeAsBytes(bytes!.buffer.asUint8List());
  });

  await tester.pumpWidget(const SizedBox());
  controller.dispose();
  await backend.shutdown();
  tester.view.reset();
}

/// A 50 MB file arriving from the laptop, which is on the slow line: in
/// automatic mode it goes through without asking and shows the slow-line
/// hint; the seeded 1.2 GB file waits ("too large for the current line").
Future<void> _slowFile(WidgetTester tester, FakeBackend backend) async {
  // The controller listens in the real zone (init ran in runAsync).
  await tester.runAsync(() async {
    backend.simulateIncomingFile(FakeBackend.laptopId, 'scan.pdf', 50 << 20);
    await Future<void>.delayed(const Duration(milliseconds: 1500));
  });
}

Future<void> _openAdvanced(WidgetTester tester, FakeBackend backend) async {
  await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
}

void main() {
  if (!_enabled) {
    test('screenshots', () {}, skip: 'set FB_SHOTS to render');
    return;
  }
  setUpAll(_loadFonts);

  const wide = Size(1100, 760);
  const narrow = Size(420, 900);
  const tall = Size(1100, 1700);
  const narrowTall = Size(420, 2300);
  final variants = [
    for (final locale in ['zh', 'en'])
      for (final theme in [ThemeMode.light, ThemeMode.dark])
        for (final narrowLayout in [false, true]) (locale, theme, narrowLayout),
  ];
  for (final (locale, theme, isNarrow) in variants) {
    final tag =
        '$locale-${theme == ThemeMode.light ? 'light' : 'dark'}-'
        '${isNarrow ? 'narrow' : 'wide'}';
    testWidgets('timeline $tag', (tester) async {
      await _shoot(
        tester,
        name: 'ux-timeline-$tag',
        size: isNarrow ? narrow : wide,
        locale: locale,
        theme: theme,
        act: _slowFile,
      );
    });
    testWidgets('settings $tag', (tester) async {
      await _shoot(
        tester,
        name: 'ux-settings-$tag',
        size: isNarrow ? narrow : wide,
        locale: locale,
        theme: theme,
        tab: 2,
      );
    });
    testWidgets('settings advanced $tag', (tester) async {
      await _shoot(
        tester,
        name: 'ux-settings-advanced-$tag',
        size: isNarrow ? narrowTall : tall,
        locale: locale,
        theme: theme,
        tab: 2,
        act: _openAdvanced,
      );
    });
    testWidgets('add device $tag', (tester) async {
      await _shoot(
        tester,
        name: 'ux-add-device-$tag',
        size: isNarrow ? narrow : wide,
        locale: locale,
        theme: theme,
        tab: 1,
        open: 'add',
      );
    });
    testWidgets('join $tag', (tester) async {
      await _shoot(
        tester,
        name: 'ux-join-$tag',
        size: isNarrow ? narrow : wide,
        locale: locale,
        theme: theme,
        tab: 1,
        open: 'add',
        act: (tester, backend) async {
          for (var i = 0; i < 6; i++) {
            await tester.pump(const Duration(milliseconds: 200));
          }
          await tester.tap(
            find.text(locale == 'zh' ? '加入另一台设备' : 'Join another device'),
          );
        },
      );
    });
  }

  testWidgets('devices page with all three states', (tester) async {
    await _shoot(
      tester,
      name: 'ux-devices-zh-light-wide',
      size: wide,
      locale: 'zh',
      theme: ThemeMode.light,
      tab: 1,
    );
  });
}
