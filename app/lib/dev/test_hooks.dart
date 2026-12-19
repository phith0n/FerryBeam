import 'dart:async';
import 'dart:io';
import 'dart:isolate';

import 'package:crypto/crypto.dart';
import 'package:flutter/foundation.dart';

import '../app.dart';
import '../backend/backend.dart';
import '../backend/rust_backend.dart';
import '../launch_options.dart';
import '../platform/platform_services.dart';
import '../platform/real_platform_services.dart';
import '../state/app_controller.dart';
import '../ui/files/file_actions.dart';
import '../ui/files/file_kind.dart';
import 'test_file.dart';

/// Unattended steps for end-to-end runs, switched on by launch options
/// (`--join=`, `--send-file=`, `--auto-accept` ...; see [TestHooksOptions]).
///
/// Everything goes through [AppController], i.e. the same calls the widgets
/// make, and every step is logged as an `FB_TEST` line (debug console /
/// logcat, plus `--test-log=PATH`) so a script can follow the run.
class TestHooks {
  TestHooks(
    this.options,
    this.controller,
    this.platform, {
    required this.allowAutoAccept,
  });

  final TestHooksOptions options;
  final AppController controller;
  final PlatformServices platform;

  /// `--auto-accept` is ignored unless the app runs from a `--data-dir`.
  final bool allowAutoAccept;

  int _shots = 0;
  final _started = <ItemId, DateTime>{};
  final _via = <ItemId, PeerConnection>{};
  final _logged = <ItemId>{};

  /// Download progress lines: first event per item in this process (after a
  /// restart it shows whether the partial file was kept), then at most one
  /// a second, and the moment all bytes are in (the core then verifies the
  /// whole-file hash before reporting `done`).
  final _progressAt = <ItemId, DateTime>{};
  final _firstBytes = <ItemId, ({DateTime at, int received})>{};
  final _allBytesAt = <ItemId, DateTime>{};
  IOSink? _logSink;

  /// File steps after downloads (save, open, reset) run one at a time.
  Future<void> _fileSteps = Future<void>.value();
  int _downloadsDone = 0;

  void log(String line) {
    final stamped = '${DateTime.now().toIso8601String()} FB_TEST $line';
    debugPrint(stamped);
    _logSink?.writeln(stamped);
  }

  Future<void> _shot(String name) async {
    final dir = options.shotDir;
    if (dir == null) return;
    _shots++;
    final path =
        '$dir${Platform.pathSeparator}${_shots.toString().padLeft(2, '0')}-$name.png';
    await captureApp(path);
    log('shot $path');
  }

  Future<void> run() async {
    if (options.log != null) {
      final file = File(options.log!);
      await file.parent.create(recursive: true);
      _logSink = file.openWrite(mode: FileMode.append);
    }
    final saveDir = options.saveReceivedTo;
    if (saveDir != null && platform is RealPlatformServices) {
      await Directory(saveDir).create(recursive: true);
      (platform as RealPlatformServices).testSaveDir = saveDir;
    }
    final self = controller.self;
    log(
      'ready id=${self?.id} name=${self?.name} '
      'members=${controller.circle?.members.length}',
    );
    controller.notices.listen(_onNotice);
    // How this device's link to the others changes (removed ...).
    CircleAlert? lastAlert;
    controller.addListener(() {
      final alert = controller.alert;
      if (alert != null && alert != lastAlert) {
        log('alert ${alert.runtimeType}');
        unawaited(
          Future<void>.delayed(
            const Duration(milliseconds: 800),
            () => _shot('alert'),
          ),
        );
      }
      lastAlert = alert;
    });

    final removeAfter = options.removePeerAfter;
    if (removeAfter != null) {
      unawaited(() async {
        final peer = await _waitForPeer();
        if (peer == null) return;
        await Future<void>.delayed(Duration(seconds: removeAfter));
        final watch = Stopwatch()..start();
        log('removing ${peer.device.name}');
        try {
          await controller.removeMember(peer.device.id);
          log(
            'removed ${peer.device.name} in ${watch.elapsedMilliseconds} ms; '
            'members=${controller.circle?.members.length}',
          );
        } on BackendException catch (e) {
          log('remove failed code=${e.code} message=${e.message}');
        }
        await Future<void>.delayed(const Duration(seconds: 1));
        await _shot('after-remove');
      }());
    }

    if (options.updateNow) {
      final updates = controller.updates;
      var started = false;
      void startWhenFound() {
        final update = updates?.available;
        if (started || updates == null || update == null) return;
        started = true;
        log('update ${update.version}: starting (${updates.mode.name})');
        unawaited(
          updates.startUpdate().whenComplete(
            () => log('update ${update.version}: handed over'),
          ),
        );
      }

      updates?.addListener(startWhenFound);
      startWhenFound();
    }

    if (options.logTimeline) {
      final seen = {for (final i in controller.items) i.id};
      controller.addListener(() {
        for (final item in controller.items) {
          if (!seen.add(item.id)) continue;
          final who = item.isMine || controller.isSelf(item.id.author)
              ? 'this device'
              : 'peer';
          switch (item) {
            case TextItem(:final text):
              log('timeline +text from $who: "$text"');
            case FileItem(
              :final name,
              :final size,
              :final state,
              :final localPath,
            ):
              log(
                'timeline +file from $who: $name size=$size '
                'state=${state.name} path=$localPath',
              );
          }
        }
      });
    }
    controller.backend.events().listen(_onEvent);
    if (options.resetAfterDownloads == 0) {
      _fileSteps = _fileSteps.then((_) => _reset());
    }

    // `direct_only` is this option's name for "never over a slow line".
    final policy = switch (options.policy) {
      'default' || 'direct_only' => RelayPolicy.standard,
      'offline' => RelayPolicy.offline,
      _ => null,
    };
    final current = controller.settings;
    if (policy != null && current != null) {
      await controller.updateSettings(
        current.copyWith(
          relayPolicy: policy,
          slowFiles: options.policy == 'direct_only'
              ? const SlowFiles.never()
              : null,
        ),
      );
      final backend = controller.backend;
      final relay = backend is RustBackend
          ? (await backend.rawDevice()).relayUrl
          : null;
      log(
        'relay policy set to ${policy.name}; relay in use: ${relay ?? 'none'}',
      );
    }

    final autostart = options.autostart;
    if (autostart != null) {
      await platform.setAutostart(autostart == 'on');
      log(
        'autostart set $autostart; reads back '
        '${await platform.autostartEnabled()}',
      );
    }

    if (options.ticketOut != null) {
      // The text code: it lives long enough for a script to pass it on.
      final ticket = await controller.createPairingTicket(TicketKind.text);
      final file = File(options.ticketOut!);
      await file.parent.create(recursive: true);
      await file.writeAsString(ticket, flush: true);
      log('ticket written to ${options.ticketOut}');
    }

    final join = options.join;
    if (join != null) {
      final ticket = join.startsWith('@')
          ? (await File(join.substring(1)).readAsString()).trim()
          : join;
      final t0 = DateTime.now();
      log('joining');
      _usedCode = true;
      try {
        await controller.pair(ticket);
        log(
          'joined in ${DateTime.now().difference(t0).inMilliseconds} ms; '
          'members=${controller.circle?.members.length}',
        );
        await Future<void>.delayed(const Duration(seconds: 2));
        await _shot('joined');
      } on BackendException catch (e) {
        log('join failed code=${e.code} message=${e.message}');
      }
    }

    final files = [...options.sendFiles];
    for (final spec in options.sendGenerated) {
      final parts = spec.split(':');
      final path =
          '${Directory.systemTemp.path}${Platform.pathSeparator}${parts[0]}';
      final mib = int.parse(parts[1]);
      await writeTestFile(
        path,
        mib << 20,
        seed: parts.length > 2 ? int.parse(parts[2]) : 1,
      );
      log('generated $path ($mib MiB)');
      files.add(path);
    }

    if (options.sendText != null || files.isNotEmpty) {
      final peer = await _waitForPeer();
      if (peer == null) {
        log('no connected member after 180 s; not sending');
        return;
      }
      log('peer ${peer.device.name} connected via ${peer.connection.name}');
      final to = _sendTarget();
      if (to == null) {
        log('no device matches --send-to=${options.sendTo}; not sending');
        return;
      }
      log('sending to ${to.isAll ? 'all devices' : to.devices!.join(', ')}');
      if (options.sendText != null) {
        await controller.sendText(options.sendText!, to);
        log('sent text "${options.sendText}"');
      }
      for (var round = 0; round < options.sendRounds; round++) {
        final wait = round == 0 ? options.sendDelay : options.sendInterval;
        if (wait > 0) {
          log('idle for $wait s before sending files');
          await Future<void>.delayed(Duration(seconds: wait));
          for (final m in controller.others) {
            log('before send: ${m.device.name} is ${m.connection.name}');
          }
        }
        if (files.isNotEmpty) {
          final watch = Stopwatch()..start();
          await controller.sendFiles(files, to);
          // send_files returns once every file is read and hashed, i.e.
          // when the entries appear on the timeline.
          log(
            'sent files ${files.join(', ')} (round ${round + 1}); '
            'prepared in ${watch.elapsedMilliseconds} ms',
          );
        }
      }
      await Future<void>.delayed(const Duration(seconds: 3));
      await _shot('sent');
    }
  }

  /// `--send-to`: one device by name, id or id prefix; all devices without
  /// it. Null when nothing matches.
  SendTo? _sendTarget() {
    final want = options.sendTo;
    if (want == null) return SendTo.all;
    for (final m in controller.others) {
      if (m.device.name == want || m.device.id.startsWith(want.toLowerCase())) {
        return SendTo.devices([m.device.id]);
      }
    }
    return null;
  }

  Future<Member?> _waitForPeer() async {
    final deadline = DateTime.now().add(const Duration(seconds: 180));
    while (DateTime.now().isBefore(deadline)) {
      for (final m in controller.others) {
        if (m.connection != PeerConnection.offline) return m;
      }
      await Future<void>.delayed(const Duration(milliseconds: 500));
    }
    return null;
  }

  /// This instance used another device's code (`--join`).
  bool _usedCode = false;

  Future<void> _onNotice(Notice notice) async {
    switch (notice) {
      case PairedNotice(:final name):
        log('paired with $name');
        // What the scripts wait for on the device that showed the code. It
        // is asked only for a text code while it has other devices; either
        // way the pairing is done now.
        if (!_usedCode) log('pairing accepted');
      case PairingNotice(:final request):
        log(
          'pairing request from ${request.device.name} '
          '(${request.device.platform.name})',
        );
        await Future<void>.delayed(const Duration(milliseconds: 1500));
        await _shot('pairing-request');
        if (options.autoAccept && allowAutoAccept) {
          await controller.respondPairing(request, accept: true);
          log('pairing accepted');
          await Future<void>.delayed(const Duration(seconds: 3));
          await _shot('paired');
        }
      case IncomingNotice(:final items, :final from):
        for (final item in items) {
          switch (item) {
            case TextItem(:final text):
              log('received text from ${from?.name}: "$text"');
            case FileItem(:final name, :final size, :final state):
              log('received file entry $name size=$size state=${state.name}');
              // Time downloads from the moment the entry arrived.
              _started.putIfAbsent(item.id, DateTime.now);
              if (options.autoDownload &&
                  (state == FileState.remote || state == FileState.failed)) {
                await controller.download(item.id);
                log('download requested for $name');
              }
          }
        }
        await Future<void>.delayed(const Duration(seconds: 1));
        await _shot('incoming');
      case DownloadedNotice():
        break;
      case ErrorNotice(:final code, :final message):
        log('error code=$code message=$message');
    }
  }

  void _onEvent(BackendEvent event) {
    switch (event) {
      case RelayConfirmNeeded(:final item, :final via):
        log('slow line confirmation asked for $item over ${via.name}');
        if (options.autoDownload) {
          unawaited(
            controller
                .confirmRelay(item, allow: true)
                .then((_) => log('slow line allowed for $item')),
          );
        }
      case TransferProgress(:final item, :final via, :final state):
        _started.putIfAbsent(item, DateTime.now);
        if (via != PeerConnection.offline) _via[item] = via;
        _logProgress(event);
        if (state == FileState.done && _logged.add(item)) {
          unawaited(_logDone(item, event.total));
        }
      case UploadProgress(:final upload, :final state)
          when state != UploadState.sending:
        log(
          'upload ${state.name} item=${upload.item} '
          'bytes=${upload.bytesSent}/${upload.total} via=${upload.via.name}',
        );
      case PeerStateChanged(:final deviceId, :final connection):
        log('peer ${deviceId.substring(0, 10)} is ${connection.name}');
      default:
        break;
    }
  }

  String? _nameOf(ItemId id) {
    for (final item in controller.items) {
      if (item is FileItem && item.id == id) return item.name;
    }
    return null;
  }

  void _logProgress(TransferProgress p) {
    final now = DateTime.now();
    final first = !_progressAt.containsKey(p.item);
    if (p.received > 0) {
      _firstBytes.putIfAbsent(p.item, () => (at: now, received: p.received));
    }
    final allIn =
        p.total > 0 &&
        p.received >= p.total &&
        !_allBytesAt.containsKey(p.item);
    if (allIn) _allBytesAt[p.item] = now;
    final last = _progressAt[p.item];
    if (!first &&
        !allIn &&
        last != null &&
        now.difference(last) < const Duration(seconds: 1)) {
      return;
    }
    _progressAt[p.item] = now;
    log(
      'download progress ${_nameOf(p.item) ?? p.item} '
      'received=${p.received} total=${p.total} '
      'rate=${(p.bytesPerSecond / 1048576).toStringAsFixed(1)}MiB/s '
      'state=${p.state.name} via=${p.via.name}'
      '${first ? ' first' : ''}${allIn ? ' all-bytes-in' : ''}',
    );
  }

  Future<void> _logDone(ItemId id, int size) async {
    final done = DateTime.now();
    final started = _started[id];
    final ms = started == null ? null : done.difference(started).inMilliseconds;
    // From the first byte this process saw to `done` (excludes waiting for
    // the download to start); verify_ms is all bytes in -> `done`.
    final first = _firstBytes[id];
    final transferMs = first == null
        ? null
        : done.difference(first.at).inMilliseconds;
    final allIn = _allBytesAt[id];
    final verifyMs = allIn == null
        ? null
        : done.difference(allIn).inMilliseconds;
    // Let the timeline reload pick up the saved path.
    await Future<void>.delayed(const Duration(seconds: 1));
    String? name;
    String? path;
    for (final item in controller.items) {
      if (item is FileItem && item.id == id) {
        name = item.name;
        path = item.localPath;
      }
    }
    String rateOf(int bytes, int? ms) => ms == null || ms <= 0
        ? '?'
        : (bytes / 1048576 / (ms / 1000)).toStringAsFixed(1);
    // Received files live inside the app (a PC cannot read them on a
    // phone), so the hook reports their SHA-256 for the scripts to compare.
    final hash = path == null ? 'missing' : await _sha256(path);
    log(
      'download done $name size=$size elapsed_ms=$ms MiB/s=${rateOf(size, ms)} '
      'transfer_ms=$transferMs '
      'transfer_MiB/s=${rateOf(size - (first?.received ?? 0), transferMs)} '
      'verify_ms=$verifyMs via=${_via[id]?.name} sha256=$hash saved=$path',
    );
    await _shot('downloaded');
    _fileSteps = _fileSteps.then((_) => _afterDownload(id));
  }

  /// `--save-received-to`, `--open-received`, `--reset-after-downloads`:
  /// the same calls a tap on the file card or its "Save as..." menu item makes.
  Future<void> _afterDownload(ItemId id) async {
    try {
      FileItem? current() {
        for (final item in controller.items) {
          if (item is FileItem && item.id == id) return item;
        }
        return null;
      }

      final item = current();
      final context = appNavigatorKey.currentState?.overlay?.context;
      if (item != null && context != null && context.mounted) {
        final saveDir = options.saveReceivedTo;
        if (saveDir != null && item.localPath != null) {
          await _settle(
            FileActions.save(context, item),
            'save ${item.name}',
            item.name,
          );
          final copy = File(
            '$saveDir${Platform.pathSeparator}${fileNameOf(item.localPath!)}',
          );
          log(
            'saved ${item.name}: copy '
            '${copy.existsSync() ? 'at ${copy.path}' : 'missing'}; '
            'exported=${current()?.exportedAt != null} '
            'kept=${current()?.localPath != null}',
          );
        }
        if (options.openReceived.contains(item.name) && context.mounted) {
          await _settle(
            FileActions.open(context, item),
            'open ${item.name}',
            item.name,
          );
        }
      }
      _downloadsDone++;
      if (options.resetAfterDownloads == _downloadsDone) await _reset();
    } catch (e) {
      log('file step failed: $e');
    }
  }

  /// Runs [action]; if it is still waiting after a moment (a dialog is up),
  /// takes a screenshot and answers with `--dialog-choice` for [name].
  Future<void> _settle(Future<void> action, String what, String name) async {
    final done = Completer<void>();
    unawaited(
      action.then(
        (_) => done.complete(),
        onError: (Object e) {
          log('$what: failed: $e');
          done.complete();
        },
      ),
    );
    // Until it finishes or a dialog is up (copying a big file takes a
    // while before "delete FerryBeam's copy?" appears).
    final navigator = appNavigatorKey.currentState;
    bool dialogUp() => navigator?.canPop() ?? false;
    for (var i = 0; i < 80 && !done.isCompleted && !dialogUp(); i++) {
      await Future<void>.delayed(const Duration(milliseconds: 250));
    }
    // Let the dialog's entrance animation finish before the screenshot.
    await Future<void>.delayed(const Duration(milliseconds: 700));
    final slug = what.replaceAll(RegExp(r'[^A-Za-z0-9.-]+'), '-');
    if (done.isCompleted) {
      log('$what: finished without a dialog');
      await _shot(slug);
      return;
    }
    final dialog = dialogUp();
    log('$what: waiting, dialog open=$dialog');
    await _shot(slug);
    final choice = options.dialogChoices[name];
    if (dialog && choice != null) {
      navigator!.pop(switch (choice) {
        'free' => true,
        'keep' => false,
        'cancel' => null,
        _ => choice,
      });
      log('$what: answered $choice');
    }
    await done.future.timeout(
      const Duration(seconds: 30),
      onTimeout: () => log('$what: still waiting after 30 s'),
    );
    log('$what: finished');
    await Future<void>.delayed(const Duration(milliseconds: 800));
    await _shot('$slug-after');
  }

  /// Starts over as a new device (what the recovery screen's button does)
  /// and reports what is left of the received files.
  Future<void> _reset() async {
    final root = controller.backend.filesRoot;
    int received() {
      if (root == null) return -1;
      final dir = Directory('$root${Platform.pathSeparator}received');
      if (!dir.existsSync()) return 0;
      return dir.listSync(recursive: true).whereType<File>().length;
    }

    log('reset as a new device: ${received()} received file(s) before');
    try {
      await controller.resetDataAndRestart();
      log('reset done: ${received()} received file(s) after');
    } catch (e) {
      log('reset failed: $e; ${received()} received file(s) left');
    }
    await Future<void>.delayed(const Duration(seconds: 2));
    await _shot('after-reset');
  }

  /// SHA-256 of a file, hex, read in a background isolate; `error:...` when
  /// it cannot be read.
  static Future<String> _sha256(String path) async {
    try {
      return await Isolate.run(() async {
        final digest = await sha256.bind(File(path).openRead()).first;
        return digest.toString();
      });
    } catch (e) {
      return 'error:${e.runtimeType}';
    }
  }
}
