// Renders the main screens as an iPhone and a Mac would show them (theme
// platform set to iOS / macOS), with the real fonts and real pictures, over
// the fake backend. For looking at layout changes without a device. The
// `p2p-` shots show the conversations as an Android phone and a Windows
// computer would.
//
//   FB_SHOTS=1 FB_SHOTS_DIR=/some/dir flutter test test/screenshots_ui_test.dart
//   FB_SHOTS=1 FB_SHOTS_DIR=build/shots flutter test \
//       test/screenshots_ui_test.dart --plain-name p2p
//
// Needs the system's CJK font: Hiragino on macOS, Microsoft YaHei on
// Windows; FB_SHOTS_CJK names another font file to use instead. Skipped
// unless FB_SHOTS is set; writes to FB_SHOTS_DIR (default:
// build/shots).
import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/l10n/gen/l10n.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/theme/tokens.dart';
import 'package:ferrybeam/ui/files/safe_image.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

final _enabled = Platform.environment['FB_SHOTS'] != null;
final _outDir = Platform.environment['FB_SHOTS_DIR'] ?? 'build/shots';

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
  const hiragino = '/System/Library/Fonts/Hiragino Sans GB.ttc';
  const yahei = r'C:\Windows\Fonts\msyh.ttc';
  // FB_SHOTS_CJK: another font file for Chinese (the App Store pictures use
  // Noto Sans SC, the same on every computer).
  final cjk =
      Platform.environment['FB_SHOTS_CJK'] ??
      (File(hiragino).existsSync() ? hiragino : yahei);
  // Under every name the app asks for, in every language: a name that is
  // not loaded falls to the test font, which draws some CJK characters as
  // boxes.
  for (final family in {
    for (final language in ['zh', 'ja', 'zh-hant'])
      ...FbType.fallbackFor(language),
  }) {
    await _loadFont(family, [cjk]);
  }
  // iOS alerts use the system face; Hiragino has Latin and CJK.
  await _loadFont('CupertinoSystemText', [cjk]);
  await _loadFont('CupertinoSystemDisplay', [cjk]);
  final flutterRoot =
      Platform.environment['FLUTTER_ROOT'] ??
      File(Platform.resolvedExecutable).parent.parent.parent.parent.parent.path;
  final icons =
      '$flutterRoot/bin/cache/artifacts/material_fonts/MaterialIcons-Regular.otf';
  await _loadFont('MaterialIcons', [icons]);
  await _loadFont('packages/material_ui/MaterialIcons', [icons]);
}

/// A few made-up photos (gradients with shapes), written once.
late final List<String> _pictures;

Future<void> _makePictures() async {
  final dir = await Directory.systemTemp.createTemp('fb-shots-');
  final sizes = [
    const Size(1200, 900),
    const Size(900, 1200),
    const Size(1200, 1200),
    const Size(1600, 900),
    const Size(1000, 1300),
    const Size(1200, 800),
  ];
  const palettes = [
    [Color(0xFF2E6BA8), Color(0xFFF2C14E)],
    [Color(0xFF1B7F6B), Color(0xFFB8E1D3)],
    [Color(0xFF8E3B46), Color(0xFFF6D6AD)],
    [Color(0xFF3D3A70), Color(0xFFE59A6A)],
    [Color(0xFF52733B), Color(0xFFDDE8B9)],
    [Color(0xFF6C4A2F), Color(0xFFE8D2B0)],
  ];
  final paths = <String>[];
  for (var i = 0; i < sizes.length; i++) {
    final size = sizes[i];
    final recorder = ui.PictureRecorder();
    final canvas = Canvas(recorder);
    final rect = Offset.zero & size;
    canvas.drawRect(
      rect,
      Paint()
        ..shader = ui.Gradient.linear(
          rect.topLeft,
          rect.bottomRight,
          palettes[i],
        ),
    );
    canvas.drawCircle(
      Offset(size.width * 0.7, size.height * 0.35),
      size.shortestSide * 0.18,
      Paint()..color = const Color(0xCCFFFFFF),
    );
    canvas.drawRect(
      Rect.fromLTWH(0, size.height * 0.72, size.width, size.height * 0.28),
      Paint()..color = const Color(0x55000000),
    );
    final image = await recorder.endRecording().toImage(
      size.width.toInt(),
      size.height.toInt(),
    );
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    final path = '${dir.path}/photo-$i.png';
    File(path).writeAsBytesSync(png!.buffer.asUint8List());
    paths.add(path);
  }
  _pictures = paths;
}

/// Landscapes for the App Store shots: a sky, a sun and a few ridges, the
/// nearest the darkest. Written once; the first is the one sent on its own.
Future<List<String>> _makeLandscapes() async {
  final dir = await Directory.systemTemp.createTemp('fb-store-');
  // Sky at the top, sky at the horizon, the nearest ridge.
  const looks = [
    [Color(0xFF3F5C9A), Color(0xFFF0A072), Color(0xFF2F3757)],
    [Color(0xFF6FB6E0), Color(0xFFFCEFCB), Color(0xFF285E4F)],
    [Color(0xFF2B3A67), Color(0xFFE8A0B0), Color(0xFF3B2F52)],
    [Color(0xFF8EC5D6), Color(0xFFF6F1E3), Color(0xFF3E5C76)],
    [Color(0xFFE07A5F), Color(0xFFF8D49A), Color(0xFF5B3A3A)],
    [Color(0xFF4A7C8C), Color(0xFFD9EAD3), Color(0xFF1F4B3F)],
    [Color(0xFF53457A), Color(0xFFF4B183), Color(0xFF2A2340)],
    [Color(0xFF9CC9E8), Color(0xFFFFF4D6), Color(0xFF6A7F3F)],
    [Color(0xFF274060), Color(0xFF9FD3C7), Color(0xFF16324F)],
    [Color(0xFFCB6D51), Color(0xFFF3C9A0), Color(0xFF4B3B47)],
    [Color(0xFF5D8AA8), Color(0xFFEFE2BA), Color(0xFF35524A)],
    [Color(0xFF3A506B), Color(0xFFF7B267), Color(0xFF1C2541)],
  ];
  const sizes = [Size(1600, 1067), Size(1200, 1600), Size(1500, 1500)];
  final paths = <String>[];
  for (var i = 0; i < looks.length; i++) {
    final size = sizes[i % sizes.length];
    final random = math.Random(41 + i);
    final recorder = ui.PictureRecorder();
    final canvas = Canvas(recorder);
    final rect = Offset.zero & size;
    final horizon = size.height * (0.52 + random.nextDouble() * 0.1);
    canvas.drawRect(
      rect,
      Paint()
        ..shader = ui.Gradient.linear(
          rect.topCenter,
          Offset(size.width / 2, horizon),
          [looks[i][0], looks[i][1]],
        ),
    );
    final sun = Offset(
      size.width * (0.25 + random.nextDouble() * 0.5),
      horizon - size.height * (0.06 + random.nextDouble() * 0.14),
    );
    canvas.drawCircle(
      sun,
      size.shortestSide * 0.16,
      Paint()
        ..color = const Color(0x40FFFFFF)
        ..maskFilter = MaskFilter.blur(
          BlurStyle.normal,
          size.shortestSide * 0.08,
        ),
    );
    canvas.drawCircle(
      sun,
      size.shortestSide * 0.055,
      Paint()..color = const Color(0xE6FFFFFF),
    );
    const ridges = 4;
    for (var r = 0; r < ridges; r++) {
      final t = (r + 1) / ridges;
      final base = horizon + (size.height - horizon) * (r / ridges) * 0.8;
      final height = size.height * (0.11 - 0.015 * r);
      final a = random.nextDouble() * 6.3;
      final b = random.nextDouble() * 6.3;
      final c = random.nextDouble() * 6.3;
      final path = Path()..moveTo(0, size.height);
      for (var x = 0.0; x <= size.width; x += size.width / 160) {
        final u = x / size.width;
        final wave =
            math.sin(u * 5.1 + a) * 0.55 +
            math.sin(u * 11.7 + b) * 0.3 +
            math.sin(u * 27.3 + c) * 0.15;
        path.lineTo(x, base - height * (0.55 + 0.45 * wave));
      }
      path
        ..lineTo(size.width, size.height)
        ..close();
      canvas.drawPath(
        path,
        Paint()..color = Color.lerp(looks[i][1], looks[i][2], 0.35 + 0.65 * t)!,
      );
    }
    final image = await recorder.endRecording().toImage(
      size.width.toInt(),
      size.height.toInt(),
    );
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    final path = '${dir.path}/IMG_${4100 + i}.png';
    File(path).writeAsBytesSync(png!.buffer.asUint8List());
    paths.add(path);
  }
  return paths;
}

/// Loads [path]'s timeline thumbnail into the image cache.
Future<void> _warm(String path, [double ratio = 2]) {
  final done = Completer<void>();
  final stream = thumbnailImage(path, ratio).resolve(ImageConfiguration.empty);
  late final ImageStreamListener listener;
  void finish() {
    if (!done.isCompleted) done.complete();
    stream.removeListener(listener);
  }

  listener = ImageStreamListener(
    (_, _) => finish(),
    onError: (_, _) => finish(),
  );
  stream.addListener(listener);
  return done.future;
}

enum _Look { iphone, mac, android, windows }

/// The locale of a language as `shownLanguage` (`l10n/language.dart`) names
/// it: `en`, `zh`, `zh-hant` or `ja`.
Locale _localeOf(String language) => language == 'zh-hant'
    ? const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant')
    : Locale(language);

/// [en], or the same words in [language].
String _say(
  String language,
  String en, {
  required String zh,
  required String zhHant,
  required String ja,
}) => switch (language) {
  'zh' => zh,
  'zh-hant' => zhHant,
  'ja' => ja,
  _ => en,
};

/// The controller and platform of the shot being taken, for the steps
/// before it.
late AppController _current;
late NoopPlatformServices _platform;

Future<void> _shoot(
  WidgetTester tester, {
  required String name,
  required _Look look,
  String locale = 'zh',
  ThemeMode theme = ThemeMode.light,
  Size? size,
  int tab = 0,
  int others = 3,
  bool seed = true,
  DateTime Function()? clock,
  double ratio = 2,
  EdgeInsets safe = EdgeInsets.zero,
  bool canScan = false,
  Future<void> Function(WidgetTester tester, FakeBackend backend)? act,
}) async {
  final phone = look == _Look.iphone || look == _Look.android;
  debugDefaultTargetPlatformOverride = switch (look) {
    _Look.iphone => TargetPlatform.iOS,
    _Look.mac => TargetPlatform.macOS,
    _Look.android => TargetPlatform.android,
    _Look.windows => TargetPlatform.windows,
  };
  final self = switch (look) {
    _Look.iphone => DevicePlatform.ios,
    _Look.mac => DevicePlatform.macos,
    _Look.android => DevicePlatform.android,
    _Look.windows => DevicePlatform.windows,
  };
  debugSafeToDecode = (_) async => true;
  final viewSize =
      size ??
      (phone
          ? const Size(390, 844)
          : (look == _Look.windows
                ? const Size(1280, 800)
                : const Size(1100, 760)));
  tester.view.physicalSize = viewSize * ratio;
  tester.view.devicePixelRatio = ratio;
  // The status bar and the home indicator of a real phone (store shots).
  final padding = FakeViewPadding(
    top: safe.top * ratio,
    bottom: safe.bottom * ratio,
  );
  tester.view.padding = padding;
  tester.view.viewPadding = padding;
  final backend = FakeBackend(
    autoSimulate: false,
    seed: seed,
    language: locale,
    selfPlatform: self,
    otherDevices: others,
    clock: clock,
  );
  final controller = AppController(backend);
  final platform = NoopPlatformServices(
    isDesktop: !phone,
    isIOS: look == _Look.iphone,
    isAndroid: look == _Look.android,
    isMacOS: look == _Look.mac,
    canScan: canScan,
  );
  _current = controller;
  _platform = platform;
  // Decoded before the timeline asks for them (in the real event loop):
  // the timeline then finds them in the image cache.
  await tester.runAsync(() => Future.wait(_pictures.map(_warm)));
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: platform,
      options: LaunchOptions(
        locale: _localeOf(locale),
        themeMode: theme,
        tab: tab,
      ),
    ),
  );
  await tester.runAsync(
    () => controller.init(
      NodeConfig(
        dataDir: '',
        deviceName: switch (look) {
          _Look.iphone => _say(
            locale,
            'My iPhone',
            zh: '我的 iPhone',
            zhHant: '我的 iPhone',
            ja: '私の iPhone',
          ),
          _Look.mac => _say(
            locale,
            'Study MacBook',
            zh: '书房的 MacBook',
            zhHant: '書房的 MacBook',
            ja: '書斎の MacBook',
          ),
          _Look.android => _say(
            locale,
            'My phone',
            zh: '我的手机',
            zhHant: '我的手機',
            ja: '私のスマートフォン',
          ),
          _Look.windows => _say(
            locale,
            'Study PC',
            zh: '书房电脑',
            zhHant: '書房電腦',
            ja: '書斎のパソコン',
          ),
        },
        platform: self,
      ),
    ),
  );
  // The seeded photos (sent together) and one more on its own, as real
  // picture files.
  final photos = controller.items
      .whereType<FileItem>()
      .where((f) => f.batchId == 'photos-1')
      .toList();
  for (final (i, photo) in photos.indexed) {
    backend.simulateLocalPath(photo.id, _pictures[i]);
  }
  await tester.runAsync(() async {
    if (!seed || others < 2) return;
    final id = backend.simulateReceivedFile(
      FakeBackend.laptopId,
      _say(
        locale,
        'whiteboard.png',
        zh: '白板.png',
        zhHant: '白板.png',
        ja: 'ホワイトボード.png',
      ),
      900 * 1024,
      at: DateTime.now().subtract(const Duration(minutes: 1)),
    );
    backend.simulateLocalPath(id, _pictures[2]);
    await Future<void>.delayed(const Duration(milliseconds: 50));
  });
  await tester.pump();
  if (act != null) await act(tester, backend);
  // Let the picture files load and decode (real I/O).
  for (var i = 0; i < 4; i++) {
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 250)),
    );
    await tester.pump(const Duration(milliseconds: 200));
  }

  final boundary = tester.renderObject<RenderRepaintBoundary>(
    find.byType(RepaintBoundary).first,
  );
  await tester.runAsync(() async {
    final image = await boundary.toImage(pixelRatio: ratio);
    final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
    image.dispose();
    final file = File('$_outDir/$name.png');
    await file.parent.create(recursive: true);
    await file.writeAsBytes(bytes!.buffer.asUint8List());
  });

  await tester.pumpWidget(const SizedBox());
  controller.dispose();
  await backend.shutdown();
  tester.view.reset();
  debugSafeToDecode = null;
  debugDefaultTargetPlatformOverride = null;
}

Future<void> _settle(WidgetTester tester) async {
  for (var i = 0; i < 8; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

Future<void> _tapKey(WidgetTester tester, String key) async {
  final target = find.byKey(ValueKey(key));
  await tester.ensureVisible(target);
  await tester.pump();
  await tester.tap(target);
  await _settle(tester);
}

void main() {
  if (!_enabled) {
    test('screenshots', () {}, skip: 'set FB_SHOTS to render');
    return;
  }
  setUpAll(() async {
    await _loadFonts();
    await _makePictures();
  });

  for (final look in [_Look.iphone, _Look.mac]) {
    final tag = look.name;
    for (final locale in ['zh', 'en']) {
      for (final theme in [ThemeMode.light, ThemeMode.dark]) {
        final t = '$tag-$locale-${theme == ThemeMode.light ? 'light' : 'dark'}';
        testWidgets('timeline $t', (tester) async {
          await _shoot(
            tester,
            name: 'timeline-$t',
            look: look,
            locale: locale,
            theme: theme,
          );
        });
      }
    }
    testWidgets('timeline older $tag', (tester) async {
      await _shoot(
        tester,
        name: 'timeline-older-$tag-zh-light',
        look: look,
        act: (tester, backend) async {
          await tester.drag(find.byType(ListView), const Offset(0, 500));
          await _settle(tester);
          await tester.runAsync(() async {
            backend.simulateIncomingText(FakeBackend.phoneId, '到了吗？');
            await Future<void>.delayed(const Duration(milliseconds: 50));
          });
          await tester.pump();
        },
      );
    });
    testWidgets('devices $tag', (tester) async {
      await _shoot(tester, name: 'devices-$tag-zh-light', look: look, tab: 1);
    });
    testWidgets('device detail $tag', (tester) async {
      await _shoot(
        tester,
        name: 'device-detail-$tag-zh-light',
        look: look,
        tab: 1,
        act: (tester, _) =>
            _tapKey(tester, 'device-row-${FakeBackend.laptopId}'),
      );
    });
    testWidgets('device detail self $tag', (tester) async {
      await _shoot(
        tester,
        name: 'device-detail-self-$tag-zh-light',
        look: look,
        tab: 1,
        act: (tester, _) => _tapKey(tester, 'device-row-self'),
      );
    });
    testWidgets('settings $tag', (tester) async {
      await _shoot(tester, name: 'settings-$tag-zh-light', look: look, tab: 2);
    });
    testWidgets('advanced $tag', (tester) async {
      await _shoot(
        tester,
        name: 'advanced-$tag-zh-light',
        look: look,
        tab: 2,
        size: look == _Look.iphone ? const Size(390, 1500) : null,
        act: (tester, _) => _tapKey(tester, 'open-advanced'),
      );
    });
    testWidgets('add device $tag', (tester) async {
      await _shoot(
        tester,
        name: 'add-device-$tag-zh-light',
        look: look,
        tab: 1,
        act: (tester, _) async {
          await tester.tap(find.text('添加设备').first);
          await _settle(tester);
          await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 100)),
          );
          await _settle(tester);
        },
      );
    });
    testWidgets('pairing request $tag', (tester) async {
      await _shoot(
        tester,
        name: 'pairing-request-$tag-zh-light',
        look: look,
        act: (tester, backend) async {
          await tester.runAsync(() async {
            backend.simulatePairingRequest(
              name: '客厅平板',
              platform: DevicePlatform.android,
            );
            await Future<void>.delayed(const Duration(milliseconds: 50));
          });
          await _settle(tester);
        },
      );
    });
    testWidgets('delete alert $tag', (tester) async {
      await _shoot(
        tester,
        name: 'delete-alert-$tag-zh-light',
        look: look,
        act: (tester, backend) async {
          await tester.runAsync(
            () => _current.openConversation(
              const Scope.withDevice(FakeBackend.phoneId),
            ),
          );
          await _settle(tester);
          await tester.tap(find.byTooltip('更多').hitTestable().first);
          await _settle(tester);
          await tester.tap(
            find.byKey(const ValueKey('menu-deleteEverywhere')).last,
          );
          await _settle(tester);
        },
      );
    });
  }

  // ---------------------------------------------------------------- plus
  // FerryBeam Plus: the card in Settings, the page and the code sheet.
  for (final look in [_Look.android, _Look.windows]) {
    for (final locale in ['en', 'zh']) {
      for (final theme in [ThemeMode.light, ThemeMode.dark]) {
        final t =
            '${look == _Look.android ? 'phone' : 'wide'}-$locale-${theme.name}';

        Future<void> shot(
          WidgetTester tester,
          String name, {
          bool on = false,
          List<String> tap = const [],
          String? error,
        }) => _shoot(
          tester,
          name: 'plus/$name-$t',
          look: look,
          locale: locale,
          theme: theme,
          tab: 2,
          act: (tester, backend) async {
            if (on) {
              await tester.runAsync(() async {
                backend.simulatePlan(
                  Plan(
                    expiresAt: DateTime(2027, 12, 28),
                    relayFileCap: 1 << 30,
                  ),
                );
                await Future<void>.delayed(const Duration(milliseconds: 50));
              });
              await _settle(tester);
            }
            for (final key in tap) {
              // A code is typed before it is sent.
              if (key == 'plus-activate') {
                backend.redeemError = error;
                await tester.enterText(
                  find.byKey(const ValueKey('plus-code')),
                  'FERRY-7K2Q-9XMD',
                );
                await tester.pump();
              }
              await _tapKey(tester, key);
            }
          },
        );

        testWidgets('plus $t', (tester) async {
          await shot(tester, '1-settings-off');
          await shot(tester, '2-settings-on', on: true);
          await shot(tester, '3-page-off', tap: ['open-plus']);
          await shot(tester, '4-code', tap: ['open-plus', 'plus-enter-code']);
          await shot(tester, '5-page-on', on: true, tap: ['open-plus']);
          const redeem = ['open-plus', 'plus-enter-code', 'plus-activate'];
          await shot(
            tester,
            '6-code-refused',
            tap: redeem,
            error: 'invalid_code',
          );
          await shot(tester, '7-just-activated', tap: redeem);
        });
      }
    }
  }

  // ----------------------------------------------------------------- p2p
  // The conversations, as an Android phone and a
  // Windows computer show them. Chinese, light.
  for (final look in [_Look.android, _Look.windows]) {
    final tag = look == _Look.android ? 'phone' : 'wide';
    final wide = look == _Look.windows;

    Future<void> open(WidgetTester tester, Scope scope) async {
      await tester.runAsync(() async {
        await _current.openConversation(scope);
        await Future<void>.delayed(const Duration(milliseconds: 50));
      });
      await _settle(tester);
    }

    Future<void> run(WidgetTester tester, void Function() step) async {
      await tester.runAsync(() async {
        step();
        await Future<void>.delayed(const Duration(milliseconds: 80));
      });
      await _settle(tester);
    }

    /// The home server's conversation with a message in every state: one
    /// that never got there, a file it has whole, one it confirmed, one in
    /// its mailbox on the server, one waiting for it to come online.
    Future<void> serverStates(WidgetTester tester, FakeBackend backend) async {
      await tester.runAsync(() async {
        backend.serverMailbox = false;
        await _current.sendText(
          '今晚 11 点再备份一次。',
          const SendTo.devices([FakeBackend.nasId]),
        );
        await Future<void>.delayed(const Duration(milliseconds: 50));
      });
      await open(tester, const Scope.withDevice(FakeBackend.nasId));
    }

    testWidgets('p2p list $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-list-$tag',
        look: look,
        act: (tester, backend) async {
          // An unread message from the laptop.
          await run(
            tester,
            () => backend.simulateIncomingText(
              FakeBackend.laptopId,
              '会议室换到 B3-301 了。',
            ),
          );
          if (wide) {
            await open(tester, const Scope.withDevice(FakeBackend.phoneId));
          }
        },
      );
    });

    testWidgets('p2p all devices $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-all-devices-$tag',
        look: look,
        act: (tester, backend) => open(tester, Scope.allDevices),
      );
    });

    testWidgets('p2p delivery details $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-delivery-details-$tag',
        look: look,
        act: (tester, backend) async {
          await open(tester, Scope.allDevices);
          final mine = _current.openItems.lastWhere((i) => i.isMine);
          await _tapKey(
            tester,
            'delivery-open-${mine.id.author}-${mine.id.seq}',
          );
        },
      );
    });

    testWidgets('p2p device chat $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-device-chat-$tag',
        look: look,
        size: wide ? null : const Size(390, 1100),
        act: serverStates,
      );
    });

    // Twelve photos from the phone, five of them here and the rest on
    // their way: one grid, one line under it.
    testWidgets('p2p receiving photos $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-receiving-photos-$tag',
        look: look,
        size: wide ? null : const Size(390, 1100),
        act: (tester, backend) async {
          late final List<ItemId> ids;
          await run(tester, () {
            ids = [
              for (var i = 0; i < 12; i++)
                backend.simulateIncomingFile(
                  FakeBackend.phoneId,
                  'IMG_${4100 + i}.jpg',
                  i < 5 ? 1 << 20 : 45 << 20,
                  batch: 'trip',
                ),
            ];
          });
          // The small ones arrive with the first step of the transfer.
          await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 300)),
          );
          await run(tester, () {
            for (var i = 0; i < 5; i++) {
              backend.simulateLocalPath(ids[i], _pictures[i]);
            }
          });
          await open(tester, const Scope.withDevice(FakeBackend.phoneId));
        },
      );
    });

    testWidgets('p2p delete menu $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-delete-menu-$tag',
        look: look,
        act: (tester, backend) async {
          await open(tester, const Scope.withDevice(FakeBackend.phoneId));
          final mine = _current.openItems.lastWhere((i) => i.isMine);
          await _tapKey(tester, 'more-${mine.id.author}-${mine.id.seq}');
        },
      );
    });

    testWidgets('p2p delete everywhere $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-delete-everywhere-$tag',
        look: look,
        act: (tester, backend) async {
          await open(tester, const Scope.withDevice(FakeBackend.phoneId));
          final mine = _current.openItems.lastWhere((i) => i.isMine);
          await _tapKey(tester, 'more-${mine.id.author}-${mine.id.seq}');
          await tester.tap(
            find.byKey(const ValueKey('menu-deleteEverywhere')).last,
          );
          await _settle(tester);
        },
      );
    });

    testWidgets('p2p target $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-target-$tag',
        look: look,
        act: (tester, backend) async {
          await tester.runAsync(() async {
            if (wide) {
              // Files dropped on a conversation are staged in its send box;
              // the send-to sheet is what files from outside get.
              _platform.shareController.add(
                SharedPayload(paths: [_pictures[0], _pictures[1]]),
              );
            } else {
              _platform.shareController.add(
                const SharedPayload(text: '会议纪要：周五 10:00，B3-204，带原型机。'),
              );
            }
            await Future<void>.delayed(const Duration(milliseconds: 100));
          });
          await _settle(tester);
        },
      );
    });

    testWidgets('p2p two devices $tag', (tester) async {
      await _shoot(tester, name: 'p2p-two-devices-$tag', look: look, others: 1);
    });

    testWidgets('p2p removed $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-removed-$tag',
        look: look,
        act: (tester, backend) async {
          await run(
            tester,
            () => backend.simulateRemoved(FakeBackend.laptopId),
          );
          await open(tester, const Scope.withDevice(FakeBackend.laptopId));
        },
      );
    });

    testWidgets('p2p list after removal $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-list-removed-$tag',
        look: look,
        act: (tester, backend) async {
          await run(
            tester,
            () => backend.simulateRemoved(FakeBackend.laptopId),
          );
        },
      );
    });

    testWidgets('p2p one other device and one removed $tag', (tester) async {
      await _shoot(
        tester,
        name: 'p2p-one-left-$tag',
        look: look,
        others: 2,
        act: (tester, backend) async {
          await run(
            tester,
            () => backend.simulateRemoved(FakeBackend.laptopId),
          );
        },
      );
    });

    testWidgets('p2p alone $tag', (tester) async {
      await _shoot(tester, name: 'p2p-alone-$tag', look: look, others: 0);
    });
  }

  // --------------------------------------------------------------- store
  // The screens behind the App Store pictures
  // (docs/development/app-store-listing.md): an iPhone 16 Pro's screen at
  // full resolution, in English, Simplified Chinese, Japanese and
  // Traditional Chinese, with content written for the page instead of the
  // seeded test content. No device of another phone platform appears in
  // them (App Review Guideline 2.3.10).
  //
  // CJK text is set in the face the headlines over the screens use: Noto
  // Sans SC, JP or TC. FB_SHOTS_CJK is the path of that font's file, so
  // each language is rendered on its own (<lang> is en, zh, ja or zh-hant):
  //
  //   FB_SHOTS=1 FB_SHOTS_CJK=<font file> flutter test \
  //       test/screenshots_ui_test.dart --name "^store <lang> "
  group('store', () {
    late List<String> photos;
    late Directory files;
    setUpAll(() async {
      photos = await _makeLandscapes();
      files = await Directory.systemTemp.createTemp('fb-store-files-');
    });

    for (final locale in ['en', 'zh', 'ja', 'zh-hant']) {
      String say(
        String en, {
        required String zh,
        required String zhHant,
        required String ja,
      }) => _say(locale, en, zh: zh, zhHant: zhHant, ja: ja);
      final today = DateTime.now();
      var now = today;
      DateTime at(int hour, int minute) =>
          DateTime(today.year, today.month, today.day, hour, minute);
      late String mac;
      late String pc;
      final pcName = say(
        'Office PC',
        zh: '办公室电脑',
        zhHant: '辦公室電腦',
        ja: '会社のパソコン',
      );

      Future<void> step(
        WidgetTester tester,
        FutureOr<void> Function() action,
      ) async {
        await tester.runAsync(() async {
          await action();
          await Future<void>.delayed(const Duration(milliseconds: 80));
        });
        await _settle(tester);
      }

      /// A file of this device with [name], to send.
      String own(String name) {
        final file = File('${files.path}/$name');
        if (!file.existsSync()) file.writeAsBytesSync(List.filled(1024, 0));
        return file.path;
      }

      Future<void> shoot(
        WidgetTester tester,
        String name, {
        int tab = 0,
        required Future<void> Function(WidgetTester tester, FakeBackend backend)
        act,
      }) => _shoot(
        tester,
        name: 'store-$name-$locale',
        look: _Look.iphone,
        locale: locale,
        size: const Size(402, 874),
        ratio: 3,
        safe: const EdgeInsets.only(top: 62, bottom: 34),
        canScan: true,
        tab: tab,
        others: 0,
        seed: false,
        clock: () => now,
        act: (tester, backend) async {
          now = at(9, 2);
          await step(tester, () {
            backend.simulatePaired(
              name: 'MacBook Pro',
              platform: DevicePlatform.macos,
            );
            backend.simulatePaired(
              name: pcName,
              platform: DevicePlatform.windows,
            );
          });
          String id(String name) => _current.others
              .firstWhere((m) => m.device.name == name)
              .device
              .id;
          mac = id('MacBook Pro');
          pc = id(pcName);
          // Until the two "added" notices have come and gone.
          for (var i = 0; i < 30; i++) {
            await tester.pump(const Duration(milliseconds: 500));
          }
          await tester.runAsync(
            () => Future.wait(photos.map((path) => _warm(path, 3))),
          );
          await act(tester, backend);
        },
      );

      void delivered(FakeBackend backend, Iterable<ItemId> ids) {
        for (final id in ids) {
          backend.simulateDelivery(id, mac, DeliveryState.delivered);
          backend.simulateDelivery(id, pc, DeliveryState.delivered);
        }
      }

      Future<void> open(WidgetTester tester, Scope scope) =>
          step(tester, () => _current.openConversation(scope));

      group(locale, () {
        // Everything sent to all devices this morning: text, a photo, files,
        // a link.
        testWidgets('all devices', (tester) async {
          await shoot(
            tester,
            'all-devices',
            act: (tester, backend) async {
              await step(tester, () async {
                now = at(9, 12);
                backend.simulateIncomingText(
                  mac,
                  say(
                    'Notes from the call:\n'
                    '• Review the new onboarding screens\n'
                    '• Beta goes out to testers on Friday',
                    zh: '通话记录：\n• 过一遍新的引导页\n• 周五把测试版发给测试用户',
                    zhHant: '通話紀錄：\n• 看一遍新的導覽畫面\n• 週五把測試版發給測試人員',
                    ja:
                        '通話メモ：\n• 新しいオンボーディング画面を確認\n'
                        '• 金曜日にベータ版をテスターへ配布',
                  ),
                  toAll: true,
                );
                backend.simulateReceivedFile(
                  mac,
                  say(
                    'Q4-roadmap.pdf',
                    zh: '第四季度路线图.pdf',
                    zhHant: '第四季路線圖.pdf',
                    ja: '第4四半期ロードマップ.pdf',
                  ),
                  1258291,
                  toAll: true,
                );
                now = at(9, 30);
                delivered(
                  backend,
                  await backend.sendFiles([photos[0]], SendTo.all),
                );
                now = at(9, 31);
                delivered(backend, [
                  await backend.sendText(
                    say(
                      'Boarding pass attached. Flight leaves at 7:45 tomorrow.',
                      zh: '登机牌发过来了，明早 7:45 的航班。',
                      zhHant: '登機證傳過去了，明天早上 7:45 的班機。',
                      ja: '搭乗券を送ります。明日の朝 7:45 の便です。',
                    ),
                    SendTo.all,
                  ),
                ]);
                delivered(
                  backend,
                  await backend.sendFiles([
                    own(
                      say(
                        'Boarding-pass.pdf',
                        zh: '登机牌.pdf',
                        zhHant: '登機證.pdf',
                        ja: '搭乗券.pdf',
                      ),
                    ),
                  ], SendTo.all),
                );
                now = at(9, 38);
                backend.simulateIncomingText(
                  mac,
                  say(
                    'Hotel for the trip: https://example.com/hotel',
                    zh: '行程的酒店：https://example.com/hotel',
                    zhHant: '這趟住的飯店：https://example.com/hotel',
                    ja: '旅行のホテル：https://example.com/hotel',
                  ),
                  toAll: true,
                );
                backend.simulateReceivedFile(
                  mac,
                  say(
                    'design-assets.zip',
                    zh: '设计素材.zip',
                    zhHant: '設計素材.zip',
                    ja: 'デザイン素材.zip',
                  ),
                  8703180,
                  toAll: true,
                );
                now = at(9, 41);
              });
              await open(tester, Scope.allDevices);
            },
          );
        });

        // The phone and a Windows computer: files and text both ways.
        testWidgets('windows', (tester) async {
          await shoot(
            tester,
            'windows',
            act: (tester, backend) async {
              await step(tester, () async {
                now = at(8, 15);
                backend.simulateReceivedFile(
                  pc,
                  say(
                    'Workshop-slides.pdf',
                    zh: '研讨会幻灯片.pdf',
                    zhHant: '研討會簡報.pdf',
                    ja: 'ワークショップ資料.pdf',
                  ),
                  25794969,
                );
                backend.simulateIncomingText(
                  pc,
                  say(
                    'Room 4B, starts at 15:00.',
                    zh: '4B 会议室，15:00 开始。',
                    zhHant: '4B 會議室，15:00 開始。',
                    ja: '4B 会議室で 15:00 開始です。',
                  ),
                );
                now = at(9, 33);
                delivered(
                  backend,
                  await backend.sendFiles([photos[4]], SendTo.devices([pc])),
                );
                now = at(9, 34);
                delivered(backend, [
                  await backend.sendText(
                    say(
                      'Whiteboard from the client meeting. Tidy up at home.',
                      zh: '客户会议的白板，回家整理。',
                      zhHant: '客戶會議的白板，回家整理。',
                      ja: '商談のホワイトボード。家で整理します。',
                    ),
                    SendTo.devices([pc]),
                  ),
                ]);
                now = at(9, 39);
                delivered(
                  backend,
                  await backend.sendFiles([
                    own(
                      say(
                        'Signed-contract.pdf',
                        zh: '已签合同.pdf',
                        zhHant: '已簽合約.pdf',
                        ja: '署名済み契約書.pdf',
                      ),
                    ),
                  ], SendTo.devices([pc])),
                );
                now = at(9, 41);
              });
              await open(tester, Scope.withDevice(pc));
            },
          );
        });

        // No network anywhere: the Mac next to the phone, over Bluetooth.
        testWidgets('bluetooth', (tester) async {
          await shoot(
            tester,
            'bluetooth',
            act: (tester, backend) async {
              await step(tester, () async {
                backend.simulatePeerState(pc, PeerConnection.offline);
                backend.simulatePeerState(mac, PeerConnection.bluetooth);
                now = at(9, 18);
                delivered(backend, [
                  await backend.sendText(
                    say(
                      'Seat 23A. Landing at 16:40 local time.',
                      zh: '23A 座，当地时间 16:40 落地。',
                      zhHant: '23A 座位，當地時間 16:40 降落。',
                      ja: '座席は 23A、現地時間 16:40 着です。',
                    ),
                    SendTo.devices([mac]),
                  ),
                ]);
                now = at(9, 26);
                backend.simulateIncomingText(
                  mac,
                  say(
                    'Outline for the talk:\n1. Why now\n2. Demo\n3. Questions',
                    zh: '演讲提纲：\n1. 为什么是现在\n2. 演示\n3. 提问',
                    zhHant: '演講大綱：\n1. 為什麼是現在\n2. 示範\n3. 提問',
                    ja: '講演の構成：\n1. なぜ今なのか\n2. デモ\n3. 質疑応答',
                  ),
                );
                backend.simulateReceivedFile(
                  mac,
                  say(
                    'talk-notes.txt',
                    zh: '演讲笔记.txt',
                    zhHant: '演講筆記.txt',
                    ja: '講演メモ.txt',
                  ),
                  12480,
                );
                now = at(9, 37);
                delivered(
                  backend,
                  await backend.sendFiles([photos[2]], SendTo.devices([mac])),
                );
                now = at(9, 41);
              });
              await open(tester, Scope.withDevice(mac));
            },
          );
        });

        // The devices and nothing else: no account, no contacts.
        testWidgets('devices', (tester) async {
          await shoot(
            tester,
            'devices',
            tab: 1,
            act: (tester, backend) async {},
          );
        });

        testWidgets('add device', (tester) async {
          await shoot(
            tester,
            'add-device',
            tab: 1,
            act: (tester, backend) async {
              await tester.tap(
                find.text(lookupL10n(_localeOf(locale)).addDevice).first,
              );
              await _settle(tester);
              await tester.runAsync(
                () => Future<void>.delayed(const Duration(milliseconds: 100)),
              );
              await _settle(tester);
            },
          );
        });
      });
    }
  });
}
