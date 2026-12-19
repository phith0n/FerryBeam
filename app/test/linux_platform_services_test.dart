@TestOn('linux')
library;

import 'dart:io';

import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/platform/real_platform_services.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'safe_image_test.dart' show png;

/// What `RealPlatformServices` asks of the Linux runner over
/// `app.ferrybeam/desktop`. Runs only on Linux, where `Platform.isLinux`
/// is what the app sees.
void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const desktop = MethodChannel('app.ferrybeam/desktop');
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

  late List<MethodCall> calls;
  late Map<String, Object?> answers;
  late RealPlatformServices platform;

  setUp(() async {
    calls = [];
    answers = {};
    messenger.setMockMethodCallHandler(desktop, (call) async {
      calls.add(call);
      return answers[call.method];
    });
    platform = RealPlatformServices();
    await platform.init();
  });
  tearDown(() => messenger.setMockMethodCallHandler(desktop, null));

  test('Linux is a computer without dragging out', () {
    expect(platform.isDesktop, isTrue);
    expect(platform.isMacOS, isFalse);
    expect(platform.canDragOut, isFalse);
    expect(platform.canScan, isFalse);
    expect(platform.canPreparePhotos, isFalse);
  });

  test('autostart, tray, quit and notifications go to the runner', () async {
    answers['getAutostart'] = true;
    expect(await platform.autostartEnabled(), isTrue);
    await platform.setAutostart(false);
    await platform.configureTray(
      showLabel: 'Open FerryBeam',
      quitLabel: 'Quit',
      tooltip: 'FerryBeam',
    );
    await platform.notify(
      const AppNotification(id: 7, title: 'Phone', body: 'hi', target: 'p'),
    );
    await platform.quit();
    expect(
      [for (final c in calls) c.method],
      ['getAutostart', 'setAutostart', 'configureTray', 'notify', 'quit'],
    );
    expect(calls[1].arguments, false);
    expect(calls[2].arguments, {
      'show': 'Open FerryBeam',
      'quit': 'Quit',
      'tooltip': 'FerryBeam',
    });
    expect(calls[3].arguments, {
      'id': 7,
      'title': 'Phone',
      'body': 'hi',
      'important': false,
      'target': 'p',
    });
  });

  test('received files: root, preview, open with, save, reveal', () async {
    const file = LocalFile(
      path: '/data/files/a/report.pdf',
      name: 'report.pdf',
      mime: 'application/pdf',
      size: 10,
    );
    await platform.setFilesRoot('/data/files');
    answers['previewFile'] = 'noApp';
    expect(await platform.preview(file), OpenResult.noApp);
    answers['openWith'] = 'dangerous';
    expect(await platform.openWith(file), OpenResult.dangerous);
    await platform.copyOut(file.path, '/home/ann/Downloads/report.pdf');
    await platform.reveal(file.path);
    expect(await platform.dragOut(file), isFalse);
    expect(
      [for (final c in calls) c.method],
      ['setFilesRoot', 'previewFile', 'openWith', 'copyOut', 'reveal'],
    );
    expect(calls[1].arguments, {
      'path': file.path,
      'name': 'report.pdf',
      'mime': 'application/pdf',
      'own': false,
      'kind': 'file',
    });
    expect(calls[3].arguments, {
      'source': file.path,
      'destination': '/home/ann/Downloads/report.pdf',
    });
    expect(calls[4].arguments, {'path': file.path});
  });

  test('a copied picture goes over as PNG only', () async {
    final dir = Directory.systemTemp.createTempSync('fb-linux-clip');
    addTearDown(() => dir.deleteSync(recursive: true));
    final picture = File('${dir.path}/dot.png')..writeAsBytesSync(png(1, 1));
    answers['copyImage'] = true;
    expect(await platform.copyImage(picture.path), isTrue);
    expect(calls.single.method, 'copyImage');
    final args = calls.single.arguments as Map;
    expect(args.keys, ['png']);
    expect(args['png'], isA<Uint8List>());
  });

  test('web addresses are opened by the runner, after the check', () async {
    await platform.openUrl('https://ferrybeam.app/download');
    await platform.openLink('http://example.com/a b');
    await expectLater(
      platform.openUrl('http://example.com'),
      throwsArgumentError,
    );
    await expectLater(
      platform.openLink('file:///etc/passwd'),
      throwsArgumentError,
    );
    expect([for (final c in calls) c.method], ['openUrl', 'openLink']);
    expect(calls[0].arguments, {'url': 'https://ferrybeam.app/download'});
    expect(calls[1].arguments, {'url': 'http://example.com/a%20b'});
  });

  test('updates open in the browser; no notification tap to collect', () async {
    expect(await platform.updateMode(), UpdateMode.download);
    // Read from next to the program (flutter_tester here, without one).
    expect(platform.linuxPackage, isNotNull);
    expect(await platform.takeNotificationTap(), isNull);
    expect(await platform.claimInstance(separateNode: false), isTrue);
    expect(calls, isEmpty);
  });

  test('the runner reports a hidden window and a notification tap', () async {
    final hidden = expectLater(platform.windowHidden, emits(null));
    final taps = expectLater(platform.notificationTaps, emits('device-1'));
    const codec = StandardMethodCodec();
    Future<void> fromNative(String method, [Object? args]) =>
        messenger.handlePlatformMessage(
          desktop.name,
          codec.encodeMethodCall(MethodCall(method, args)),
          (_) {},
        );
    await fromNative('windowHidden');
    await fromNative('notificationTapped', {'target': 'device-1'});
    await hidden;
    await taps;
  });
}
