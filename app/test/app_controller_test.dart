import 'dart:io';

import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:flutter_test/flutter_test.dart';

/// Refuses the first start like the core does for a data directory from an
/// incompatible version.
class _OldDataBackend extends FakeBackend {
  _OldDataBackend() : super(autoSimulate: false);

  int starts = 0;

  @override
  Future<void> start(NodeConfig config) {
    starts++;
    if (starts == 1) {
      throw const BackendException('storage', 'database schema too old');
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
      await File('${dir.path}/ferrybeam.db').writeAsString('old');
      final backend = _OldDataBackend();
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
      expect(controller.ready, isTrue);
      expect(backend.starts, 2);

      controller.dispose();
      await backend.shutdown();
    },
  );
}
