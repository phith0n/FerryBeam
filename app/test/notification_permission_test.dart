import 'dart:async';

import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/platform/ble_bridge.dart';
import 'package:ferrybeam/platform/notification_permission.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/src/rust/api/node.dart' show FbBleCommand;
import 'package:ferrybeam/state/app_controller.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

const _config = NodeConfig(
  dataDir: '',
  deviceName: 'Pixel 8',
  platform: DevicePlatform.android,
);

const _ticket = 'ferrybeam:pair:0123456789abcdef0123';

/// The system's permission dialogs: which are on screen, and the most that
/// ever were at once.
class _Screen {
  final showing = <String>{};
  final shown = <String>[];
  int most = 0;
  final _answers = <String, Completer<void>>{};

  Future<void> show(String dialog) {
    showing.add(dialog);
    shown.add(dialog);
    if (showing.length > most) most = showing.length;
    return (_answers[dialog] = Completer<void>()).future;
  }

  /// The user answers [dialog].
  Future<void> answer(String dialog) async {
    showing.remove(dialog);
    _answers.remove(dialog)!.complete();
    await pumpEventQueue();
  }
}

/// Android's notification question, shown on [_Screen].
class _Platform extends NoopPlatformServices {
  _Platform(this.screen) : super(isAndroid: true);

  final _Screen screen;

  @override
  Future<bool> requestNotificationPermission() async {
    notificationPermissionRequests++;
    await screen.show('notifications');
    return true;
  }
}

class _Node implements BleNode {
  @override
  Stream<FbBleCommand> attach() => const Stream.empty();
  @override
  void detach() {}
  @override
  void adapter({required bool on}) {}
  @override
  void linkUp({
    required int link,
    required bool central,
    required int maxChunk,
  }) {}
  @override
  void linkDown({required int link}) {}
  @override
  void chunk({required int link, required Uint8List data}) {}
  @override
  void sent({required int link, required int count}) {}
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;

  late _Screen screen;
  late _Platform platform;

  setUp(() {
    screen = _Screen();
    platform = _Platform(screen);
    // Android's Bluetooth side: the permission is needed and asking shows
    // the dialog on [screen].
    messenger.setMockMethodCallHandler(bleChannel, (call) async {
      switch (call.method) {
        case 'permission':
          return 'needed';
        case 'requestPermission':
          await screen.show('bluetooth');
          return 'granted';
      }
      return null;
    });
  });

  tearDown(() => messenger.setMockMethodCallHandler(bleChannel, null));

  /// What `main` does once the node runs.
  Future<AppController> launch(FakeBackend backend) async {
    final controller = AppController(backend, ble: BleBridge(_Node()));
    addTearDown(controller.dispose);
    await controller.init(_config);
    NotificationPermission(controller, platform).start();
    unawaited(controller.enableBluetooth());
    await pumpEventQueue();
    return controller;
  }

  FakeBackend backend({required int others}) =>
      FakeBackend(autoSimulate: false, otherDevices: others)
        ..pairDelay = Duration.zero;

  test('a fresh install is asked nothing at launch', () async {
    final controller = await launch(backend(others: 0));
    controller.notifyListeners();
    await pumpEventQueue();
    expect(platform.notificationPermissionRequests, 0);
    expect(screen.shown, isEmpty);
  });

  test('already paired: notifications first, then Bluetooth', () async {
    await launch(backend(others: 1));
    expect(screen.shown, ['notifications']);
    await screen.answer('notifications');
    expect(screen.shown, ['notifications', 'bluetooth']);
    await screen.answer('bluetooth');
    expect(screen.most, 1);
    expect(platform.notificationPermissionRequests, 1);
  });

  test(
    'joining while the Bluetooth dialog shows: notifications after it',
    () async {
      final controller = await launch(backend(others: 0));
      controller.addDeviceOpened();
      await pumpEventQueue();
      expect(screen.shown, ['bluetooth']);

      await controller.pair(_ticket);
      await pumpEventQueue();
      expect(controller.others, isNotEmpty);
      expect(screen.shown, ['bluetooth']);
      expect(platform.notificationPermissionRequests, 0);

      await screen.answer('bluetooth');
      expect(screen.shown, ['bluetooth', 'notifications']);
      await screen.answer('notifications');
      expect(screen.most, 1);

      // Asked once per run.
      controller.notifyListeners();
      await pumpEventQueue();
      expect(platform.notificationPermissionRequests, 1);
    },
  );

  test('the device whose code was used is asked once it is paired', () async {
    final fake = backend(others: 0);
    final controller = await launch(fake);
    controller.addDeviceOpened();
    await pumpEventQueue();
    await screen.answer('bluetooth');
    expect(platform.notificationPermissionRequests, 0);

    fake.simulatePairingRequest(
      name: 'Study desktop',
      platform: DevicePlatform.windows,
    );
    await pumpEventQueue();
    await controller.respondPairing(
      controller.pairingRequests.single,
      accept: true,
    );
    await pumpEventQueue();
    expect(screen.shown, ['bluetooth', 'notifications']);
    await screen.answer('notifications');
    expect(screen.most, 1);
  });

  test('a platform error lets the next change ask again', () async {
    final failing = _FailingOnce(screen);
    final controller = AppController(backend(others: 1));
    addTearDown(controller.dispose);
    await controller.init(_config);
    NotificationPermission(controller, failing).start();
    await pumpEventQueue();
    expect(failing.notificationPermissionRequests, 1);
    expect(screen.shown, isEmpty);

    controller.notifyListeners();
    await pumpEventQueue();
    expect(failing.notificationPermissionRequests, 2);
    expect(screen.shown, ['notifications']);
  });

  test('Bluetooth refused once: asked again only when the add-device page '
      'opens without any network', () async {
    var requests = 0;
    messenger.setMockMethodCallHandler(bleChannel, (call) async {
      switch (call.method) {
        case 'permission':
          return requests == 0 ? 'needed' : 'denied';
        case 'requestPermission':
          requests++;
          await screen.show('bluetooth');
          return requests == 1 ? 'denied' : 'granted';
      }
      return null;
    });
    final controller = await launch(backend(others: 0));
    controller.addDeviceOpened();
    await pumpEventQueue();
    await screen.answer('bluetooth');
    expect(controller.bluetoothAttached, isFalse);

    // With a network Bluetooth is not needed: not asked again.
    controller.addDeviceOpened();
    await pumpEventQueue();
    expect(screen.shown, ['bluetooth']);

    controller.addDeviceOpened(offline: true);
    await pumpEventQueue();
    expect(screen.shown, ['bluetooth', 'bluetooth']);
    await screen.answer('bluetooth');
    expect(controller.bluetoothAttached, isTrue);
  });
}

/// The first notification question fails on the platform side.
class _FailingOnce extends _Platform {
  _FailingOnce(super.screen);

  @override
  Future<bool> requestNotificationPermission() async {
    if (notificationPermissionRequests == 0) {
      notificationPermissionRequests++;
      throw PlatformException(code: 'no_activity');
    }
    return super.requestNotificationPermission();
  }
}
