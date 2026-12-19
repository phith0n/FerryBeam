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

  test('outbox copies go with their entry, at start and on reset', () async {
    final tmp = await Directory.systemTemp.createTemp('fb-outbox-ctl-');
    final outbox = '${tmp.path}/outbox';
    File put(String folder) =>
        File('$outbox/$folder/f.jpg')..createSync(recursive: true);
    final sent = put('sent');
    final orphan = put('orphan');
    // Sweeps look from two hours on, past the guard for files still being
    // prepared.
    final later = DateTime.now().add(const Duration(hours: 2));

    final backend = _OldDataBackend();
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

    final again = put('sent');
    put('orphan');
    await controller.sendFiles([again.path]);
    await Future<void>.delayed(const Duration(milliseconds: 50));
    // The sweep keeps what the timeline points at and drops the rest.
    expect(await controller.sweepOutbox(), 0); // all too new
    expect(await controller.sweepOutbox(now: later), 1);
    expect(again.existsSync(), isTrue);
    expect(Directory('$outbox/orphan').existsSync(), isFalse);

    // Deleting the entry deletes its copy.
    final item = controller.items.whereType<FileItem>().firstWhere(
      (i) => i.localPath == again.path,
    );
    await controller.delete(item.id);
    expect(Directory('$outbox/sent').existsSync(), isFalse);
    expect(sent.path, again.path);
    expect(orphan.path, isNotEmpty);

    controller.dispose();
    await backend.close();
    await tmp.delete(recursive: true);
  });
}
