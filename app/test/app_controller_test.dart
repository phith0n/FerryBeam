import 'dart:io';

import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:flutter_test/flutter_test.dart';

/// Refuses the first start like the core does for a data directory it
/// cannot read.
class _UnreadableDataBackend extends FakeBackend {
  _UnreadableDataBackend() : super(autoSimulate: false);

  int starts = 0;

  @override
  Future<void> start(NodeConfig config) {
    starts++;
    if (starts == 1) {
      throw const BackendException('storage', 'incompatible layout');
    }
    return super.start(config);
  }

  // The fake cannot restart after a real shutdown; RustBackend can. The node
  // never started here, so there is nothing to close.
  @override
  Future<void> shutdown() async {}

  Future<void> close() => super.shutdown();
}

/// Can "restart" in place: the fake keeps its state across start/shutdown,
/// so a restart here is a start that finds the node already running.
class _RestartableBackend extends FakeBackend {
  _RestartableBackend() : super(autoSimulate: false);

  int starts = 0;

  @override
  Future<void> start(NodeConfig config) {
    starts++;
    return super.start(config);
  }

  @override
  Future<void> shutdown() async {}

  Future<void> close() => super.shutdown();
}

void main() {
  test(
    'resetting this device leaves the others and starts over as a new one',
    () async {
      final dir = await Directory.systemTemp.createTemp('fb-reset-device-');
      await File('${dir.path}/identity.key').writeAsString('old identity');
      final backend = _RestartableBackend();
      final controller = AppController(backend);
      await controller.init(
        NodeConfig(
          dataDir: dir.path,
          deviceName: 'Test',
          platform: DevicePlatform.windows,
        ),
      );
      expect(controller.others, isNotEmpty);
      controller.setUiPrefs(
        controller.uiPrefs.copyWith(enterSends: !controller.uiPrefs.enterSends),
      );

      await controller.resetDevice();
      expect(backend.leaves, 1);
      expect(await dir.exists(), isFalse);
      expect(backend.starts, 2);
      expect(controller.ready, isTrue);
      expect(controller.startError, isNull);
      // Nothing of the old device is left: no other devices, default
      // preferences.
      expect(controller.others, isEmpty);
      expect(controller.uiPrefs, const UiPrefs());

      controller.dispose();
      await backend.close();
    },
  );

  test(
    'an unreadable data directory can be cleared and the node restarted',
    () async {
      final dir = await Directory.systemTemp.createTemp('fb-reset-');
      await File('${dir.path}/ferrybeam.db').writeAsString('unreadable');
      final backend = _UnreadableDataBackend();
      final controller = AppController(backend);
      final config = NodeConfig(
        dataDir: dir.path,
        deviceName: 'Test',
        platform: DevicePlatform.windows,
      );

      await expectLater(
        controller.init(config),
        throwsA(isA<BackendException>()),
      );
      expect(controller.ready, isFalse);
      expect(controller.startErrorCode, 'storage');

      await controller.resetDataAndRestart();
      expect(await dir.exists(), isFalse);
      expect(controller.startError, isNull);
      // A new device is on the official relay (nothing chosen) by itself.
      expect(controller.settings?.relayMode, RelayMode.official);
      expect(controller.connection?.server, ServerMode.official);
      expect(controller.ready, isTrue);
      expect(backend.starts, 2);

      controller.dispose();
      await backend.shutdown();
    },
  );

  test('one other device: a list while a device that left has messages, '
      'one conversation again once they are deleted', () async {
    final backend = FakeBackend(autoSimulate: false, otherDevices: 2);
    final controller = AppController(backend);
    await controller.init(
      const NodeConfig(
        dataDir: '',
        deviceName: 'Test',
        platform: DevicePlatform.windows,
      ),
    );
    Future<void> settle() async {
      for (var i = 0; i < 5; i++) {
        await Future<void>.delayed(Duration.zero);
      }
    }

    expect(controller.listMode, isTrue);
    backend.simulateRemoved(FakeBackend.laptopId);
    await settle();
    expect(controller.others, hasLength(1));
    expect(controller.listMode, isTrue);

    const laptop = Scope.withDevice(FakeBackend.laptopId);
    await controller.openConversation(laptop);
    expect(await controller.deleteConversation(laptop), greaterThan(0));
    await settle();
    expect(await backend.timeline(laptop), isEmpty);
    expect(controller.openScope, isNull);
    expect(controller.hasLeftConversations, isFalse);
    expect(controller.listMode, isFalse);
    expect(controller.shownScope, Scope.everything);

    controller.dispose();
    await backend.shutdown();
  });

  group('point to point', () {
    Future<(FakeBackend, AppController)> start({int others = 3}) async {
      final backend = FakeBackend(autoSimulate: false, otherDevices: others);
      final controller = AppController(backend);
      await controller.init(
        const NodeConfig(
          dataDir: '',
          deviceName: 'Test',
          platform: DevicePlatform.windows,
        ),
      );
      return (backend, controller);
    }

    Future<void> settle() => Future<void>.delayed(Duration.zero);

    test('where a message written in a conversation goes', () async {
      final (backend, controller) = await start();
      expect(controller.listMode, isTrue);
      expect(controller.targetFor(Scope.allDevices), SendTo.all);
      expect(
        controller.targetFor(const Scope.withDevice(FakeBackend.phoneId)),
        const SendTo.devices([FakeBackend.phoneId]),
      );
      // A device that is not a member: nothing can be sent there.
      expect(controller.targetFor(Scope.withDevice('ff' * 32)), isNull);
      controller.dispose();
      await backend.shutdown();

      // One other device: everything is one conversation with it.
      final (one, single) = await start(others: 1);
      expect(single.listMode, isFalse);
      expect(single.shownScope, Scope.everything);
      expect(
        single.targetFor(Scope.everything),
        const SendTo.devices([FakeBackend.phoneId]),
      );
      single.dispose();
      await one.shutdown();

      // None: nothing to send to.
      final (none, alone) = await start(others: 0);
      expect(alone.targetFor(Scope.everything), isNull);
      await expectLater(
        alone.sendText('hello', SendTo.all),
        throwsA(
          isA<BackendException>().having(
            (e) => e.code,
            'code',
            'no_recipients',
          ),
        ),
      );
      alone.dispose();
      await none.shutdown();
    });

    test('the fake refuses a device that is not a member', () async {
      final (backend, controller) = await start();
      await expectLater(
        backend.sendText('x', SendTo.devices(['ff' * 32])),
        throwsA(
          isA<BackendException>().having((e) => e.code, 'code', 'not_member'),
        ),
      );
      controller.dispose();
      await backend.shutdown();
    });

    test('a change to one message is applied in place, in the timeline '
        'order, and in the conversation it belongs to', () async {
      final (backend, controller) = await start();
      await controller.openConversation(
        const Scope.withDevice(FakeBackend.phoneId),
      );
      final before = controller.openItems.length;

      // A message written earlier (the sender was offline) goes in at the
      // time it was written, not at the end.
      final late = backend.simulateIncomingText(
        FakeBackend.phoneId,
        'written an hour ago',
        at: DateTime.now().subtract(const Duration(hours: 1)),
      );
      await settle();
      expect(controller.openItems, hasLength(before + 1));
      expect(controller.openItems.last.id, isNot(late));
      final ids = <ItemId>[for (final i in controller.openItems) i.id];
      expect(ids, orderedEquals(List<ItemId>.of(ids)..sort(ItemId.byTimeline)));

      // Elsewhere: not in this conversation, but counted as unread there.
      backend.simulateIncomingText(FakeBackend.laptopId, 'for the laptop row');
      await settle();
      expect(controller.openItems, hasLength(before + 1));
      expect(
        controller.unread[const Scope.withDevice(FakeBackend.laptopId)],
        1,
      );
      expect(controller.conversations.first.scope, isNot(Scope.allDevices));

      // A delivery state changes: the same message, a new state.
      final id = await controller.sendText(
        'hi',
        const SendTo.devices([FakeBackend.phoneId]),
      );
      await settle();
      backend.simulateDelivery(id, FakeBackend.phoneId, DeliveryState.refused);
      await settle();
      final item = controller.openItems.singleWhere((i) => i.id == id);
      expect(item.deliveries.single.state, DeliveryState.refused);

      // Deleted elsewhere: gone here too.
      backend.simulateDeletedElsewhere(late);
      await settle();
      expect(controller.openItems.any((i) => i.id == late), isFalse);
      controller.dispose();
      await backend.shutdown();
    });

    test('each arrival is announced once, in its own conversation', () async {
      final (backend, controller) = await start();
      final notices = <IncomingNotice>[];
      controller.notices.listen((n) {
        if (n is IncomingNotice) notices.add(n);
      });
      backend.simulateIncomingText(FakeBackend.laptopId, 'one');
      backend.simulateIncomingText(FakeBackend.phoneId, 'two', toAll: true);
      await settle();
      await settle();
      expect(notices.map((n) => n.scope).toSet(), {
        const Scope.withDevice(FakeBackend.laptopId),
        Scope.allDevices,
      });
      expect(
        notices.firstWhere((n) => n.scope == Scope.allDevices).senderName,
        'Pixel 8',
      );
      // A delivery state or a download step is not an arrival.
      final id = await controller.sendText('mine', SendTo.all);
      await settle();
      backend.simulateDelivery(id, FakeBackend.nasId, DeliveryState.expired);
      await settle();
      expect(notices, hasLength(2));
      controller.dispose();
      await backend.shutdown();
    });

    test('the last target is remembered across starts', () async {
      final dir = await Directory.systemTemp.createTemp('fb-target-');
      final config = NodeConfig(
        dataDir: dir.path,
        deviceName: 'Test',
        platform: DevicePlatform.windows,
      );
      var backend = FakeBackend(autoSimulate: false);
      var controller = AppController(backend);
      await controller.init(config);
      expect(controller.lastTarget, isNull);
      await controller.sendText(
        'x',
        const SendTo.devices([FakeBackend.laptopId]),
      );
      expect(
        controller.lastTarget,
        const Scope.withDevice(FakeBackend.laptopId),
      );
      controller.dispose();
      await backend.shutdown();

      backend = FakeBackend(autoSimulate: false);
      controller = AppController(backend);
      await controller.init(config);
      expect(
        controller.lastTarget,
        const Scope.withDevice(FakeBackend.laptopId),
      );
      controller.dispose();
      await backend.shutdown();
      await dir.delete(recursive: true);
    });
  });

  test('outbox copies are swept at start and cleared on reset', () async {
    final tmp = await Directory.systemTemp.createTemp('fb-outbox-ctl-');
    final outbox = '${tmp.path}/outbox';
    File put(String folder) =>
        File('$outbox/$folder/f.jpg')..createSync(recursive: true);
    put('before');
    // Sweeps look from two hours on, past the guard for files still being
    // prepared.
    final later = DateTime.now().add(const Duration(hours: 2));

    final backend = _UnreadableDataBackend();
    final controller = AppController(backend, outboxDir: outbox);
    final config = NodeConfig(
      dataDir: '${tmp.path}/data',
      deviceName: 'Test',
      platform: DevicePlatform.ios,
    );
    await expectLater(controller.init(config), throwsA(anything));
    await controller.resetDataAndRestart();
    // Starting over removes every copy of the old identity.
    expect(Directory(outbox).existsSync(), isFalse);

    put('left');
    expect(await controller.sweepOutbox(), 0); // too new
    expect(await controller.sweepOutbox(now: later), 1);
    expect(Directory('$outbox/left').existsSync(), isFalse);

    controller.dispose();
    await backend.close();
    await tmp.delete(recursive: true);
  });
}
