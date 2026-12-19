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

void main() {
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
