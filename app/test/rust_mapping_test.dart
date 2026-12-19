// Unit tests for the bridge <-> app model mapping (lib/backend/rust_mapping.dart).
// The generated Fb* classes are plain Dart values, so no native library is
// needed here.
import 'package:ferrybeam/backend/models.dart';
import 'package:ferrybeam/backend/rust_mapping.dart';
import 'package:ferrybeam/src/rust/api/node.dart';
import 'package:flutter_test/flutter_test.dart';

const _a = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa';
const _b = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb';
const _c = 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc';

FbFile _file({
  String state = 'downloading',
  String path = 'relay',
  int done = 512,
  String? errorCode,
  String? error,
  String? localPath,
  String? donePath,
  bool internal = false,
  int? storedAtMs,
  int? exportedAtMs,
}) => FbFile(
  name: 'a.bin',
  size: 1024,
  mime: 'application/octet-stream',
  batchId: 'batch',
  relPath: 'dir/a.bin',
  state: state,
  bytesDone: done,
  localPath: localPath,
  error: error,
  errorCode: errorCode,
  path: path,
  donePath: donePath,
  internal: internal,
  storedAtMs: storedAtMs,
  exportedAtMs: exportedAtMs,
);

FbItem _fileItem(FbFile file) => FbItem(
  id: const FbItemId(author: _a, seq: 7),
  timestampMs: 1794730797073,
  hlc: 7,
  authorName: 'PC',
  isMine: false,
  toAll: false,
  recipients: const [
    FbRecipient(device: _b, name: 'Phone', platform: 'android', isSelf: true),
  ],
  deliveries: const [],
  file: file,
);

void main() {
  group('enums', () {
    test('file states cover every core state', () {
      const expected = {
        'local': FileState.local,
        'remote': FileState.remote,
        'queued': FileState.queued,
        'waiting_peer': FileState.queued,
        'downloading': FileState.transferring,
        'waiting_direct': FileState.awaitingDirect,
        'need_relay_confirm': FileState.awaitingRelayConfirm,
        'done': FileState.done,
        'failed': FileState.failed,
        'source_unavailable': FileState.sourceUnavailable,
      };
      expected.forEach((core, app) {
        expect(fileStateFromCore(core), app, reason: core);
      });
      expect(fileStateFromCore('something_new'), FileState.failed);
    });

    test('connection states', () {
      expect(connectionFromCore('direct'), PeerConnection.direct);
      expect(connectionFromCore('relay'), PeerConnection.relay);
      expect(connectionFromCore('bluetooth'), PeerConnection.bluetooth);
      expect(connectionFromCore('offline'), PeerConnection.offline);
    });

    test('relay policy round trips', () {
      for (final p in RelayPolicy.values) {
        expect(relayPolicyFromCore(relayPolicyToCore(p)), p);
      }
      expect(relayPolicyToCore(RelayPolicy.standard), 'default');
      expect(relayPolicyToCore(RelayPolicy.offline), 'offline');
    });

    test('the slow-line file rule round trips', () {
      for (final (core, rule) in const [
        ('10485760', SlowFiles.standard),
        ('0', SlowFiles.askAbove(0)),
        ('unlimited', SlowFiles.unlimited()),
        ('never', SlowFiles.never()),
      ]) {
        expect(slowFilesFromCore(core), rule);
        expect(slowFilesToCore(rule), core);
      }
      expect(slowFilesFromCore('something_new'), SlowFiles.standard);
    });

    test('platforms', () {
      expect(platformFromCore('android'), DevicePlatform.android);
      expect(platformFromCore('windows'), DevicePlatform.windows);
      expect(platformFromCore('web'), DevicePlatform.web);
      expect(platformToCore(DevicePlatform.web), 'web');
      expect(platformFromCore('unknown'), DevicePlatform.cli);
      expect(platformToCore(DevicePlatform.windows), 'windows');
    });
  });

  test('item ids round trip', () {
    final id = itemIdFromCore(const FbItemId(author: _a, seq: 42));
    expect(id, const ItemId(_a, 42));
    final back = itemIdToCore(id);
    expect(back.author, _a);
    expect(back.seq, 42);
  });

  test('circle: self first, own state ignored', () {
    final circle = circleFromCore(
      const FbCircle(
        members: [
          FbMember(
            id: _a,
            name: 'PC',
            platform: 'windows',
            isSelf: true,
            state: 'offline',
            inSync: false,
          ),
          FbMember(
            id: _b,
            name: 'Phone',
            platform: 'android',
            relayUrl: 'https://relay.example/',
            isSelf: false,
            state: 'direct',
            inSync: true,
          ),
        ],
      ),
    );
    expect(circle.self.device.id, _a);
    expect(circle.others.single.device.name, 'Phone');
    expect(circle.others.single.connection, PeerConnection.direct);
    expect(circle.others.single.relayUrl, 'https://relay.example/');
  });

  test('settings round trip', () {
    const raw = FbSettings(
      relayPolicy: 'offline',
      slowFiles: 'never',
      autoDownloadLimit: 20971520,
      relay: 'custom',
      relayUrl: 'https://r.example/',
    );
    final s = settingsFromCore(raw);
    expect(s.relayPolicy, RelayPolicy.offline);
    expect(s.slowFiles, const SlowFiles.never());
    expect(s.relayMode, RelayMode.custom);
    expect(s.autoDownloadLimit, 20971520);
    expect(s.serverUrl, isNull);
    final back = settingsToCore(s);
    expect(back.relayPolicy, 'offline');
    expect(back.slowFiles, 'never');
    expect(back.autoDownloadLimit, 20971520);
    expect(back.relay, 'custom');
    expect(back.relayUrl, raw.relayUrl);
    for (final (core, mode) in [
      ('official', RelayMode.official),
      ('iroh_public', RelayMode.irohPublic),
    ]) {
      final s = settingsFromCore(
        FbSettings(relayPolicy: 'default', slowFiles: '10485760', relay: core),
      );
      expect(s.relayMode, mode);
      expect(s.relayUrl, isNull);
      expect(settingsToCore(s).relay, core);
    }
    expect(
      settingsToCore(s.copyWith(clearAutoDownloadLimit: true))
          .autoDownloadLimit,
      isNull,
    );
  });

  group('timeline items', () {
    test('text', () {
      final item = itemFromCore(
        const FbItem(
          id: FbItemId(author: _b, seq: 3),
          timestampMs: 1000,
          hlc: 3,
          authorName: 'Phone',
          isMine: false,
          toAll: true,
          recipients: [
            FbRecipient(
              device: _a,
              name: 'PC',
              platform: 'windows',
              isSelf: true,
            ),
            FbRecipient(device: _c, name: 'Tablet', isSelf: false),
          ],
          deliveries: [],
          text: '你好',
        ),
      );
      expect(item, isA<TextItem>());
      expect((item as TextItem).text, '你好');
      expect(item.timestamp.millisecondsSinceEpoch, 1000);
      expect(item.id, const ItemId(_b, 3));
      // Who sent it, whether it was this device, and whom it was for.
      expect(item.authorName, 'Phone');
      expect(item.isMine, isFalse);
      expect(item.toAll, isTrue);
      expect(item.recipients, const [
        Recipient(
          device: _a,
          name: 'PC',
          platform: DevicePlatform.windows,
          isSelf: true,
        ),
        Recipient(device: _c, name: 'Tablet'),
      ]);
      expect(item.otherRecipients.single.device, _c);
      expect(item.deliveries, isEmpty);
    });

    test('a message sent from here carries a state per recipient', () {
      final item = itemFromCore(
        const FbItem(
          id: FbItemId(author: _a, seq: 117632523434721281),
          timestampMs: 1794730797073,
          hlc: 117632523434721281,
          authorName: 'PC',
          isMine: true,
          toAll: false,
          recipients: [
            FbRecipient(
              device: _b,
              name: 'Phone',
              platform: 'android',
              isSelf: false,
            ),
          ],
          deliveries: [
            FbDelivery(device: _b, state: 'sent', updatedMs: 1794730797100),
          ],
          text: 'hi',
        ),
      );
      // The stamp is used whole: it is the message's id on every device.
      expect(item.id.seq, 117632523434721281);
      expect(item.isMine, isTrue);
      expect(item.deliveries.single.device, _b);
      expect(item.deliveries.single.state, DeliveryState.sent);
      expect(
        item.deliveries.single.updatedAt.millisecondsSinceEpoch,
        1794730797100,
      );
    });

    test('delivery states cover every core state', () {
      const expected = {
        'waiting': DeliveryState.waiting,
        'sent': DeliveryState.sent,
        'delivered': DeliveryState.delivered,
        'expired': DeliveryState.expired,
        'cancelled': DeliveryState.cancelled,
        'refused': DeliveryState.refused,
      };
      expected.forEach((core, app) {
        expect(deliveryStateFromCore(core), app, reason: core);
      });
      // Something a newer core knows: not shown.
      expect(deliveryStateFromCore('something_new'), DeliveryState.cancelled);
    });

    test('scopes and targets both ways', () {
      expect(scopeToCore(Scope.everything), const FbScope.everything());
      expect(scopeToCore(Scope.allDevices), const FbScope.all());
      expect(
        scopeToCore(const Scope.withDevice(_b)),
        const FbScope.with_(device: _b),
      );
      for (final scope in [
        Scope.everything,
        Scope.allDevices,
        const Scope.withDevice(_b),
      ]) {
        expect(scopeFromCore(scopeToCore(scope)), scope);
      }
      expect(sendToCore(SendTo.all), const FbSendTo.all());
      expect(
        sendToCore(const SendTo.devices([_b])),
        const FbSendTo.devices(devices: [_b]),
      );
    });

    test('a conversation keeps the platform of a device that left', () {
      final c = conversationFromCore(
        const FbConversation(
          scope: FbScope.with_(device: _b),
          name: 'Old phone',
          platform: 'android',
          isMember: false,
        ),
      );
      expect(c.scope, const Scope.withDevice(_b));
      expect(c.name, 'Old phone');
      expect(c.platform, DevicePlatform.android);
      expect(c.isMember, isFalse);
      expect(c.last, isNull);
      final all = conversationFromCore(
        FbConversation(
          scope: const FbScope.all(),
          name: '',
          isMember: true,
          last: _fileItem(_file()),
        ),
      );
      expect(all.scope, Scope.allDevices);
      expect(all.platform, isNull);
      expect(all.last, isA<FileItem>());
    });

    test('a file whose sources are all gone says why', () {
      final item = itemFromCore(
        _fileItem(
          _file(
            state: 'source_unavailable',
            path: 'offline',
            errorCode: 'not_member',
            error: 'no member holds this file any more',
          ),
        ),
      ) as FileItem;
      expect(item.state, FileState.sourceUnavailable);
      expect(item.error, 'not_member');
    });

    test('downloading file carries path and rate', () {
      final item =
          itemFromCore(_fileItem(_file()), bytesPerSecond: 99) as FileItem;
      expect(item.state, FileState.transferring);
      expect(item.received, 512);
      expect(item.size, 1024);
      expect(item.progress, 0.5);
      expect(item.via, PeerConnection.relay);
      expect(item.bytesPerSecond, 99);
      expect(item.batchId, 'batch');
      expect(item.relPath, 'dir/a.bin');
    });

    test('finished file shows the persisted done path, no rate', () {
      final item = itemFromCore(
        _fileItem(
          _file(
            state: 'done',
            path: 'offline',
            done: 1024,
            localPath: r'C:\d.bin',
            donePath: 'direct',
          ),
        ),
        bytesPerSecond: 99,
      ) as FileItem;
      expect(item.state, FileState.done);
      expect(item.via, PeerConnection.direct);
      expect(item.bytesPerSecond, 0);
      expect(item.localPath, r'C:\d.bin');
    });

    test('failure prefers the stable error code', () {
      final item = itemFromCore(
        _fileItem(
          _file(
            state: 'failed',
            path: 'offline',
            errorCode: 'hash_mismatch',
            error: 'hash mismatch after retry',
          ),
        ),
      ) as FileItem;
      expect(item.state, FileState.failed);
      expect(item.via, isNull);
      expect(item.error, 'hash_mismatch');
    });
  });

  group('events', () {
    test('subscribed marker maps to nothing', () {
      expect(eventsFromCore(const FbEvent.subscribed()), isEmpty);
    });

    test('timeline and circle', () {
      expect(
        eventsFromCore(const FbEvent.timelineChanged()).single,
        isA<TimelineChanged>().having((e) => e.item, 'item', isNull),
      );
      // The message the change is about is passed on, not dropped.
      expect(
        eventsFromCore(
          const FbEvent.timelineChanged(item: FbItemId(author: _a, seq: 9)),
        ).single,
        isA<TimelineChanged>().having(
          (e) => e.item,
          'item',
          const ItemId(_a, 9),
        ),
      );
      expect(
        eventsFromCore(const FbEvent.circleChanged()).single,
        isA<CircleChanged>(),
      );
    });

    test('transfer progress keeps state, path and rate', () {
      final e =
          eventsFromCore(
                const FbEvent.transferProgress(
                  item: FbItemId(author: _a, seq: 7),
                  state: 'done',
                  bytesDone: 1024,
                  total: 1024,
                  path: 'direct',
                ),
                bytesPerSecond: 5,
              ).single
              as TransferProgress;
      expect(e.item, const ItemId(_a, 7));
      expect(e.state, FileState.done);
      expect(e.received, 1024);
      expect(e.total, 1024);
      expect(e.via, PeerConnection.direct);
      expect(e.bytesPerSecond, 5);
    });

    test('peer state', () {
      final e =
          eventsFromCore(const FbEvent.peerState(device: _b, state: 'relay'))
                  .single
              as PeerStateChanged;
      expect(e.deviceId, _b);
      expect(e.connection, PeerConnection.relay);
    });

    test('pairing request', () {
      final now = DateTime(2026, 11, 15, 12);
      final r = pairingFromCore(
        const FbPairingRequest(
          requestId: 12,
          device: _b,
          name: 'Pixel 8',
          platform: 'android',
        ),
        now: now,
      );
      expect(r.requestId, '12');
      expect(r.device.name, 'Pixel 8');
      expect(r.device.platform, DevicePlatform.android);
      expect(r.expiresAt, now.add(pairingResponseTimeout));
      final e =
          eventsFromCore(
                const FbEvent.pairingRequest(
                  request: FbPairingRequest(
                    requestId: 12,
                    device: _b,
                    name: 'Pixel 8',
                    platform: 'android',
                  ),
                ),
              ).single
              as PairingRequested;
      expect(e.request.requestId, '12');
    });

    test('ticket spent', () {
      for (final (qr, kind) in [
        (true, TicketKind.qr),
        (false, TicketKind.text),
      ]) {
        final e = eventsFromCore(FbEvent.ticketSpent(qr: qr)).single;
        expect((e as TicketSpent).kind, kind);
      }
    });

    test('paired', () {
      final e =
          eventsFromCore(const FbEvent.paired(device: _b, name: 'Pixel 8'))
                  .single
              as Paired;
      expect(e.deviceId, _b);
      expect(e.name, 'Pixel 8');
    });

    test('relay confirmation', () {
      final e =
          eventsFromCore(
                const FbEvent.relayConfirmNeeded(
                  item: FbItemId(author: _a, seq: 7),
                  size: 30000000,
                  path: 'bluetooth',
                ),
              ).single
              as RelayConfirmNeeded;
      expect(e.item, const ItemId(_a, 7));
      expect(e.size, 30000000);
      expect(e.via, PeerConnection.bluetooth);
    });

    test('errors; removal from the circle also forces a re-read', () {
      final plain = eventsFromCore(
        const FbEvent.error(
          code: 'source_unavailable',
          message: 'gone',
          item: FbItemId(author: _a, seq: 7),
        ),
      );
      expect(plain, hasLength(1));
      final err = plain.single as BackendError;
      expect(err.code, 'source_unavailable');
      expect(err.item, const ItemId(_a, 7));
      expect(err.device, isNull);

      // The device an error is about is passed on.
      final full =
          eventsFromCore(
                const FbEvent.error(
                  code: 'mailbox_full',
                  message: 'mailbox of bbbbbbbbbb is full',
                  device: _b,
                ),
              ).single
              as BackendError;
      expect(full.device, _b);

      final removed = eventsFromCore(
        const FbEvent.error(code: 'removed_from_circle', message: 'removed'),
      );
      expect(removed.map((e) => e.runtimeType), [
        BackendError,
        CircleChanged,
        TimelineChanged,
      ]);
    });

    test('send preparing', () {
      final e =
          eventsFromCore(
                const FbEvent.sendPreparing(
                  sendId: 2,
                  filesDone: 1,
                  filesTotal: 3,
                  bytesDone: 10,
                  bytesTotal: 30,
                ),
              ).single
              as SendPreparing;
      expect(e.sendId, 2);
      expect(e.filesDone, 1);
      expect(e.filesTotal, 3);
      expect(e.bytesDone, 10);
      expect(e.bytesTotal, 30);
      expect(e.finished, isFalse);
      expect(
        const SendPreparing(
          sendId: 2,
          filesDone: 3,
          filesTotal: 3,
          bytesDone: 30,
          bytesTotal: 30,
        ).finished,
        isTrue,
      );
    });

    test('upload progress', () {
      final e =
          eventsFromCore(
                const FbEvent.uploadProgress(
                  uploadId: 3,
                  item: FbItemId(author: _a, seq: 7),
                  peer: _b,
                  state: 'done',
                  bytesSent: 1024,
                  total: 1024,
                  path: 'relay',
                ),
              ).single
              as UploadProgress;
      expect(e.state, UploadState.done);
      expect(e.upload.uploadId, 3);
      expect(e.upload.item, const ItemId(_a, 7));
      expect(e.upload.peer, _b);
      expect(e.upload.bytesSent, 1024);
      expect(e.upload.via, PeerConnection.relay);
      expect(uploadStateFromCore('sending'), UploadState.sending);
      expect(uploadStateFromCore('aborted'), UploadState.aborted);
      final u = uploadFromCore(
        const FbUpload(
          uploadId: 4,
          item: FbItemId(author: _a, seq: 8),
          peer: _b,
          bytesSent: 10,
          total: 20,
          path: 'direct',
        ),
      );
      expect(u.uploadId, 4);
      expect(u.total, 20);
      expect(u.via, PeerConnection.direct);
    });

    test('lag forces a full re-read', () {
      expect(
        eventsFromCore(const FbEvent.lagged(missed: 3))
            .map((e) => e.runtimeType),
        [CircleChanged, TimelineChanged],
      );
    });
  });

  test('bridge errors become BackendException with the same code', () {
    final e = exceptionFromCore(
      const FbError(code: 'ticket_expired', message: 'the ticket expired'),
    );
    expect(e.code, 'ticket_expired');
    expect(e.message, 'the ticket expired');
  });

  group('internal storage', () {
    test('a file kept inside FerryBeam carries its times', () {
      final item = itemFromCore(
        _fileItem(
          _file(
            state: 'done',
            done: 1024,
            localPath: '/data/files/received/abc-7/a.bin',
            internal: true,
            storedAtMs: 1794730797073,
            exportedAtMs: 1794730800000,
          ),
        ),
      ) as FileItem;
      expect(item.internal, isTrue);
      expect(item.localPath, '/data/files/received/abc-7/a.bin');
      expect(item.storedAt, DateTime.fromMillisecondsSinceEpoch(1794730797073));
      expect(
        item.exportedAt,
        DateTime.fromMillisecondsSinceEpoch(1794730800000),
      );
    });

    test('a file sent by reference is external', () {
      final item = itemFromCore(
        _fileItem(_file(state: 'local', done: 1024, localPath: '/x')),
      ) as FileItem;
      expect(item.internal, isFalse);
      expect(item.storedAt, isNull);
      expect(item.exportedAt, isNull);
    });

    test('storage usage and clean-up reports', () {
      final usage = storageFromCore(
        const FbStorageUsage(
          receivedFiles: 3,
          receivedBytes: 300,
          sentFiles: 1,
          sentBytes: 50,
          exportedFiles: 2,
          exportedBytes: 120,
          partialBytes: 7,
          totalBytes: 400,
          volumeFree: 1000,
          volumeTotal: 20000,
          overLimit: false,
          lowSpace: true,
        ),
      );
      expect(usage.totalBytes, 400);
      expect(usage.fileCount, 4);
      expect(usage.exportedBytes, 120);
      expect(usage.volumeFree, 1000);
      expect(usage.lowSpace, isTrue);
      expect(usage.overLimit, isFalse);

      final report = cleanupFromCore(
        const FbCleanupReport(files: 2, bytes: 99, busy: 1, keptForPeers: 3),
      );
      expect(report.files, 2);
      expect(report.bytes, 99);
      expect(report.busy, 1);
      expect(report.keptForPeers, 3);
    });

    test('storage warning event', () {
      final events = eventsFromCore(
        const FbEvent.storageWarning(
          totalBytes: 6000000000,
          overLimit: true,
          lowSpace: false,
        ),
      );
      final warning = events.single as StorageWarning;
      expect(warning.overLimit, isTrue);
      expect(warning.lowSpace, isFalse);
    });
  });
}
