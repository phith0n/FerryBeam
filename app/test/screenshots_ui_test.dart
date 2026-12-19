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
// Windows. Skipped unless FB_SHOTS is set; writes to FB_SHOTS_DIR (default:
// build/shots).
import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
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
  final cjk = File(hiragino).existsSync() ? hiragino : yahei;
  await _loadFont('PingFang SC', [cjk]);
  await _loadFont('Microsoft YaHei UI', [cjk]);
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

/// Loads [path]'s timeline thumbnail into the image cache.
Future<void> _warm(String path) {
  final done = Completer<void>();
  final stream = thumbnailImage(path, 2).resolve(ImageConfiguration.empty);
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
  tester.view.physicalSize = viewSize * 2;
  tester.view.devicePixelRatio = 2;
  final backend = FakeBackend(
    autoSimulate: false,
    chinese: locale == 'zh',
    selfPlatform: self,
    otherDevices: others,
  );
  final controller = AppController(backend);
  final platform = NoopPlatformServices(
    isDesktop: !phone,
    isIOS: look == _Look.iphone,
    isAndroid: look == _Look.android,
    isMacOS: look == _Look.mac,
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
        locale: Locale(locale),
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
          _Look.iphone => locale == 'zh' ? '我的 iPhone' : 'My iPhone',
          _Look.mac => locale == 'zh' ? '书房的 MacBook' : 'Study MacBook',
          _Look.android => locale == 'zh' ? '我的手机' : 'My phone',
          _Look.windows => locale == 'zh' ? '书房电脑' : 'Study PC',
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
    if (others < 2) return;
    final id = backend.simulateReceivedFile(
      FakeBackend.laptopId,
      locale == 'zh' ? '白板.png' : 'whiteboard.png',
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
    final image = await boundary.toImage(pixelRatio: 2);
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
              _platform.simulateDrop!([_pictures[0], _pictures[1]]);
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
}
