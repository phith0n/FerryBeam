// End-to-end test of RustBackend over the real core: two nodes in one
// process pair, exchange text, and send files both ways (one over 100 MB).
//
// Needs the native bridge library built for the host, so it is skipped
// unless FB_BRIDGE_LIB points at it:
//
//   cd rust; cargo build --release; cd ..
//   $env:FB_BRIDGE_LIB = "$PWD\rust\target\release\ferrybeam_bridge.dll"
//   flutter test test\rust_backend_e2e_test.dart
//
// FB_E2E_BIG_MB overrides the size of the big file (default 120).
@TestOn('windows')
library;

import 'dart:async';
import 'dart:io';
import 'dart:math';

import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/rust_backend.dart';
import 'package:ferrybeam/src/rust/frb_generated.dart';
import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart';
import 'package:flutter_test/flutter_test.dart';

final _lib = Platform.environment['FB_BRIDGE_LIB'];

void main() {
  if (_lib == null) {
    test('RustBackend end to end', () {}, skip: 'set FB_BRIDGE_LIB to run');
    return;
  }

  late Directory tmp;
  final a = RustBackend(officialServices: false);
  final b = RustBackend(officialServices: false);
  final eventsA = <BackendEvent>[];
  final eventsB = <BackendEvent>[];

  setUpAll(() async {
    await RustLib.init(externalLibrary: ExternalLibrary.open(_lib!));
    tmp = await Directory.systemTemp.createTemp('fb-e2e-');
    await a.start(
      NodeConfig(
        dataDir: '${tmp.path}\\a',
        deviceName: 'Node A',
        platform: DevicePlatform.windows,
      ),
    );
    await b.start(
      NodeConfig(
        dataDir: '${tmp.path}\\b',
        deviceName: 'Node B',
        platform: DevicePlatform.android,
      ),
    );
    a.events().listen(eventsA.add);
    b.events().listen(eventsB.add);
  });

  tearDownAll(() async {
    await a.shutdown();
    await b.shutdown();
    // ignore: avoid_print
    print('FB_E2E both nodes shut down');
    // shutdown() releases every file handle: the directory can go at once.
    await tmp.delete(recursive: true);
  });

  test('start is idempotent and state is readable', () async {
    await a.start(
      NodeConfig(
        dataDir: '${tmp.path}\\a',
        deviceName: 'ignored',
        platform: DevicePlatform.windows,
      ),
    );
    final self = await a.device();
    expect(self.name, 'Node A');
    expect(self.id, hasLength(64));
    final circle = await a.circle();
    expect(circle.members, hasLength(1));
    expect(circle.self.isSelf, isTrue);
    final settings = await a.settings();
    expect(settings.relayPolicy, RelayPolicy.standard);
    expect(await a.timeline(Scope.everything), isEmpty);
  });

  test('errors carry the core error code', () async {
    await expectLater(
      b.pair('ferrybeam:pair:garbage'),
      throwsA(
        isA<BackendException>().having((e) => e.code, 'code', 'invalid_ticket'),
      ),
    );
    // Alone: nobody to send to.
    await expectLater(
      a.sendText('hello', SendTo.all),
      throwsA(
        isA<BackendException>().having((e) => e.code, 'code', 'no_recipients'),
      ),
    );
  });

  test('pairing through a code', () async {
    final text = await a.createPairingTicket(TicketKind.text);
    final ticket = await a.createPairingTicket(TicketKind.qr);
    expect(ticket, startsWith('ferrybeam:pair:'));
    expect(text, isNot(ticket));
    // Two devices that are each on their own: nobody is asked, and both
    // are told whom they were paired with.
    await b.pair(ticket);
    expect(await a.pendingPairingRequests(), isEmpty);
    expect(eventsA.whereType<PairingRequested>(), isEmpty);
    final onA = await _waitFor(() async {
      final paired = eventsA.whereType<Paired>();
      return paired.isEmpty ? null : paired.first;
    }, what: 'the paired event on A');
    expect(onA.name, 'Node B');
    final onB = await _waitFor(() async {
      final paired = eventsB.whereType<Paired>();
      return paired.isEmpty ? null : paired.first;
    }, what: 'the paired event on B');
    expect(onB.name, 'Node A');
    // The page closes: the code that was not used stops working.
    await a.voidPairingTickets();

    expect((await a.circle()).members, hasLength(2));
    expect((await b.circle()).members, hasLength(2));
    expect(eventsB.whereType<CircleChanged>(), isNotEmpty);
    final path = await _waitFor(() async {
      final peer = (await b.circle()).others.single;
      return peer.connection == PeerConnection.offline ? null : peer.connection;
    }, what: 'B connected to A');
    // ignore: avoid_print
    print('FB_E2E paired; B reaches A via ${path.name}');
  });

  test('text both ways', () async {
    await expectLater(
      a.sendText('', SendTo.all),
      throwsA(
        isA<BackendException>().having(
          (e) => e.code,
          'code',
          'invalid_argument',
        ),
      ),
    );
    await a.sendText('浣犲ソ from A', SendTo.all);
    await b.sendText('hello from B', SendTo.all);
    for (final node in [a, b]) {
      final texts = await _waitFor(() async {
        final items = await node.timeline(Scope.everything);
        final texts = items.whereType<TextItem>().map((t) => t.text).toSet();
        return texts.length == 2 ? texts : null;
      }, what: 'both texts');
      expect(texts, {'浣犲ソ from A', 'hello from B'});
    }
    expect(eventsB.whereType<TimelineChanged>(), isNotEmpty);
  });

  test('a message names its recipient and reports delivery', () async {
    final aId = (await a.device()).id;
    final bId = (await b.device()).id;
    final id = await a.sendText('just for B', SendTo.devices([bId]));
    // Delivered: B is online and confirms it.
    final sent = await _waitFor(() async {
      final item = await a.item(id);
      final states = item?.deliveries.map((d) => d.state).toList();
      return states != null &&
              states.length == 1 &&
              states.single == DeliveryState.delivered
          ? item
          : null;
    }, what: 'delivered to B');
    expect(sent.isMine, isTrue);
    expect(sent.toAll, isFalse);
    expect(sent.otherRecipients.single.device, bId);
    expect(sent.otherRecipients.single.name, 'Node B');
    expect(sent.otherRecipients.single.platform, DevicePlatform.android);
    // The same id on B, from A, for B.
    final got = await _waitFor(() => b.item(id), what: 'the text on B');
    expect(got.isMine, isFalse);
    expect(got.authorName, 'Node A');
    expect(got.recipients.single.isSelf, isTrue);
    expect(got.deliveries, isEmpty);
    // In B's conversation with A, not among the ones to all devices.
    expect(
      (await b.timeline(Scope.withDevice(aId))).any((i) => i.id == id),
      isTrue,
    );
    expect(
      (await b.timeline(Scope.allDevices)).any((i) => i.id == id),
      isFalse,
    );
    final list = await b.conversations();
    final withA = list.firstWhere((c) => c.scope == Scope.withDevice(aId));
    expect(withA.name, 'Node A');
    expect(withA.platform, DevicePlatform.windows);
    expect(withA.isMember, isTrue);
    expect(withA.last?.id, id);
    // A device that is not a member is refused.
    await expectLater(
      a.sendText('nobody', SendTo.devices(['ab' * 32])),
      throwsA(
        isA<BackendException>().having((e) => e.code, 'code', 'not_member'),
      ),
    );
  });

  test('files both ways, including one over 100 MB', () async {
    final bigMb =
        int.tryParse(Platform.environment['FB_E2E_BIG_MB'] ?? '') ?? 120;
    final src = Directory('${tmp.path}\\src')..createSync();
    final small = await _writeRandom('${src.path}\\small.bin', 3 << 20);
    final big = await _writeRandom('${src.path}\\big.bin', bigMb << 20);
    final back = await _writeRandom('${src.path}\\back.txt', 1 << 20);

    final t0 = DateTime.now();
    await a.sendFiles([small.path, big.path], SendTo.all);
    await b.sendFiles([back.path], SendTo.all);

    Future<FileItem> doneOn(RustBackend node, String name) => _waitFor(
      () async {
        for (final item in await node.timeline(Scope.everything)) {
          if (item is FileItem && item.name == name) {
            if (item.state == FileState.failed) {
              fail('$name failed: ${item.error}');
            }
            if (item.state == FileState.done) return item;
            // B announces itself as a phone, whose default auto-download
            // limit is 20 MiB: bigger files wait for an explicit download.
            if (item.state == FileState.remote) await node.download(item.id);
          }
        }
        return null;
      },
      what: '$name downloaded',
      timeout: const Duration(minutes: 8),
    );

    final gotBig = await doneOn(b, 'big.bin');
    final bigMs = DateTime.now().difference(t0).inMilliseconds;
    final gotSmall = await doneOn(b, 'small.bin');
    final gotBack = await doneOn(a, 'back.txt');

    for (final (got, want) in [
      (gotBig, big),
      (gotSmall, small),
      (gotBack, back),
    ]) {
      expect(got.localPath, isNotNull);
      expect(got.size, want.lengthSync());
      expect(await _sameBytes(File(got.localPath!), want), isTrue);
    }
    // The sender's own entries stay `local`.
    final mine = (await a.timeline(Scope.everything))
        .whereType<FileItem>()
        .firstWhere((f) => f.name == 'big.bin');
    expect(mine.state, FileState.local);

    // The sender sees its uploads, and they end as `done`.
    final uploads = eventsA.whereType<UploadProgress>().toList();
    expect(uploads.where((u) => u.state == UploadState.done), isNotEmpty);
    expect(await a.uploads(), isEmpty);
    // Finished downloads remember the path their bytes came over.
    expect(gotBig.via, PeerConnection.direct);

    final progress = eventsB.whereType<TransferProgress>().toList();
    expect(progress, isNotEmpty);
    final via = progress
        .where((p) => p.via != PeerConnection.offline)
        .map((p) => p.via.name)
        .toSet();
    // ignore: avoid_print
    print(
      'FB_E2E big.bin ${big.lengthSync()} bytes in $bigMs ms '
      '(${(big.lengthSync() / 1048576 / (bigMs / 1000)).toStringAsFixed(1)} MiB/s), '
      'paths seen: $via, saved to ${gotBig.localPath}',
    );
  }, timeout: const Timeout(Duration(minutes: 10)));

  test('settings round trip', () async {
    final before = await a.settings();
    await a.setSettings(
      before.copyWith(
        slowFiles: const SlowFiles.never(),
        autoDownloadLimit: 1 << 20,
      ),
    );
    final after = await a.settings();
    expect(after.slowFiles, const SlowFiles.never());
    expect(after.autoDownloadLimit, 1 << 20);
    // A new node is on the official relay (nothing stored); an explicit iroh choice and a custom
    // relay are stored as such (offline, so no relay is contacted).
    expect(before.relayMode, RelayMode.official);
    expect(before.serverUrl, isNull);
    for (final next in [
      before.copyWith(
        relayPolicy: RelayPolicy.offline,
        relayMode: RelayMode.irohPublic,
      ),
      before.copyWith(
        relayPolicy: RelayPolicy.offline,
        relayUrl: 'https://relay.example.com',
      ),
    ]) {
      await a.setSettings(next);
      final back = await a.settings();
      expect(back.relayMode, next.relayMode);
      expect(back.relayUrl, next.relayUrl);
      expect(await a.relayConnected(), isFalse, reason: 'no relay offline');
    }
    await a.setSettings(before);
    expect((await a.settings()).relayPolicy, before.relayPolicy);
    expect((await a.settings()).relayMode, RelayMode.official);
  });

  test('local network only and back: the peer reconnects', () async {
    // What "None, local network only" and "Automatic" write into the core.
    final before = await a.settings();
    await a.setSettings(before.copyWith(relayPolicy: RelayPolicy.offline));
    expect((await a.settings()).relayPolicy, RelayPolicy.offline);
    expect((await a.rawDevice()).relayUrl, isNull, reason: 'no relay');
    await a.setSettings(before.copyWith(relayPolicy: RelayPolicy.standard));
    final path = await _waitFor(() async {
      final peer = (await a.circle()).others.single;
      return peer.connection == PeerConnection.offline ? null : peer.connection;
    }, what: 'B reachable again after leaving local-only');
    // ignore: avoid_print
    print('FB_E2E back from local-only; B reachable via ${path.name}');
  });

  test('delete takes a message off this device only', () async {
    final id = await b.sendText('only gone on A', SendTo.all);
    await _waitFor(() async {
      final items = await a.timeline(Scope.everything);
      return items.any((i) => i.id == id) ? true : null;
    }, what: 'text on A');
    await a.delete(id);
    expect(await a.item(id), isNull);
    expect(await b.item(id), isNotNull);
  });

  test('delete from all devices takes it off both sides', () async {
    final text = (await a.timeline(Scope.everything))
        .whereType<TextItem>()
        .first;
    await a.deleteEverywhere(text.id);
    await _waitFor(() async {
      final items = await b.timeline(Scope.everything);
      return items.any((i) => i.id == text.id) ? null : true;
    }, what: 'delete synced');
  });
}

Future<T> _waitFor<T>(
  Future<T?> Function() probe, {
  required String what,
  Duration timeout = const Duration(seconds: 60),
}) async {
  final deadline = DateTime.now().add(timeout);
  while (true) {
    final value = await probe();
    if (value != null) return value;
    if (DateTime.now().isAfter(deadline)) {
      throw TimeoutException('waiting for $what', timeout);
    }
    await Future<void>.delayed(const Duration(milliseconds: 250));
  }
}

Future<File> _writeRandom(String path, int size) async {
  final random = Random(size);
  final block = Uint8List(1 << 20);
  for (var i = 0; i < block.length; i++) {
    block[i] = random.nextInt(256);
  }
  final sink = File(path).openWrite();
  for (var written = 0, n = 0; written < size; n++) {
    // Vary every block so no two MiB are alike.
    block[0] = n & 0xff;
    block[1] = (n >> 8) & 0xff;
    final take = min(block.length, size - written);
    sink.add(Uint8List.fromList(block.sublist(0, take)));
    written += take;
  }
  await sink.close();
  return File(path);
}

Future<bool> _sameBytes(File x, File y) async {
  if (x.lengthSync() != y.lengthSync()) return false;
  final rx = await x.open();
  final ry = await y.open();
  try {
    while (true) {
      final bx = await rx.read(1 << 20);
      final by = await ry.read(1 << 20);
      if (bx.length != by.length) return false;
      if (bx.isEmpty) return true;
      for (var i = 0; i < bx.length; i++) {
        if (bx[i] != by[i]) return false;
      }
    }
  } finally {
    await rx.close();
    await ry.close();
  }
}
