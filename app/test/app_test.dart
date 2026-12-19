import 'dart:async';

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/relay_limits.dart';
import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/platform/relay_probe.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/ui/settings/connection_settings.dart';
import 'package:ferrybeam/ui/files/file_actions.dart';
import 'package:ferrybeam/ui/files/safe_image.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

/// Everything a test needs to drive the app over the fake backend.
class Harness {
  Harness(this.backend, this.controller, this.platform);

  final FakeBackend backend;
  final AppController controller;
  final NoopPlatformServices platform;

  /// Stops the fake's timers; call at the end of every test.
  Future<void> close(WidgetTester tester) async {
    await tester.pumpWidget(const SizedBox());
    controller.dispose();
    await backend.shutdown();
  }
}

Future<Harness> pumpApp(
  WidgetTester tester, {
  Size size = const Size(1200, 900),
  bool desktop = true,
  bool ios = false,
  int tab = 0,
  ConnectionPrefs prefs = const ConnectionPrefs(),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);

  final backend = FakeBackend(autoSimulate: false);
  final controller = AppController(backend)..connectionPrefs = prefs;
  final platform = NoopPlatformServices(
    isDesktop: desktop,
    isAndroid: !desktop && !ios,
    isIOS: ios,
  );
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: platform,
      options: LaunchOptions(locale: const Locale('en'), tab: tab),
    ),
  );
  // Started inside the test's fake-async zone (not runAsync), so the fake
  // backend's timers and event deliveries are driven by tester.pump().
  var failed = false;
  unawaited(
    controller
        .init(
          const NodeConfig(
            dataDir: '',
            deviceName: 'Test PC',
            platform: DevicePlatform.windows,
          ),
        )
        .then((_) {}, onError: (Object _) => failed = true),
  );
  for (var i = 0; i < 5 && !controller.ready; i++) {
    await tester.pump();
  }
  await tester.pump();
  expect(failed, isFalse);
  expect(controller.ready, isTrue);
  return Harness(backend, controller, platform);
}

void main() {
  group('timeline', () {
    testWidgets('shows peers with their route and the seeded entries', (
      tester,
    ) async {
      final h = await pumpApp(tester);

      expect(find.text('Pixel 8'), findsWidgets);
      expect(find.text('Connected'), findsWidgets);
      expect(find.text('Connected, slower'), findsWidgets);
      expect(find.text('Not connected'), findsWidgets);
      expect(find.textContaining('480 216'), findsOneWidget);

      await h.close(tester);
    });

    testWidgets('sends text typed in the composer', (tester) async {
      final h = await pumpApp(tester);

      await tester.enterText(find.byType(TextField), 'hello from the test');
      await tester.pump();
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();

      expect(find.text('hello from the test'), findsOneWidget);
      expect(h.controller.items.last, isA<TextItem>());

      await h.close(tester);
    });

    testWidgets('download progress reaches the entry', (tester) async {
      final h = await pumpApp(tester);

      final moving = h.controller.items.whereType<FileItem>().singleWhere(
        (f) => f.state == FileState.transferring,
      );
      await tester.pump(const Duration(seconds: 2));
      final later = h.controller.items.whereType<FileItem>().singleWhere(
        (f) => f.id == moving.id,
      );
      expect(later.received, greaterThan(moving.received));

      await h.close(tester);
    });

    testWidgets('a share from another app is sent only after confirming', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 860),
      );
      final before = h.controller.items.length;

      h.platform.shareController.add(
        const SharedPayload(text: 'shared but refused'),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Send to all your devices?'), findsOneWidget);
      await tester.tap(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.text('Cancel'),
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(h.controller.items.length, before);

      h.platform.shareController.add(
        const SharedPayload(text: 'shared and confirmed'),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('shared and confirmed'), findsOneWidget);
      await tester.tap(find.widgetWithText(FilledButton, 'Send'));
      await tester.pump();
      await tester.pump();
      final last = h.controller.items.last;
      expect(last, isA<TextItem>());
      expect((last as TextItem).text, 'shared and confirmed');

      await h.close(tester);
    });

    testWidgets('dropped files are sent', (tester) async {
      final h = await pumpApp(tester);

      h.platform.simulateDrop!([r'C:\tmp\notes.txt']);
      await tester.pump();
      await tester.pump();

      expect(find.text('notes.txt'), findsOneWidget);

      await h.close(tester);
    });
  });

  group('devices', () {
    testWidgets('lists members and answers a pairing request', (tester) async {
      final h = await pumpApp(tester, tab: 1);

      expect(find.text('Test PC'), findsWidgets);
      expect(find.text('Work laptop'), findsOneWidget);

      h.backend.simulatePairingRequest(
        name: 'New tablet',
        platform: DevicePlatform.android,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('New tablet wants to join'), findsWidgets);

      await tester.tap(find.text('Allow').last);
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));

      expect(h.controller.pairingRequests, isEmpty);
      expect(
        h.controller.others.map((m) => m.device.name),
        contains('New tablet'),
      );

      await h.close(tester);
    });

    testWidgets('shows a pairing code for a new device', (tester) async {
      final h = await pumpApp(tester, tab: 1);

      await tester.tap(find.text('Add a device'));
      await tester.pump();
      await tester.pump();
      await tester.pump();

      expect(find.textContaining('ferrybeam:pair:'), findsOneWidget);
      expect(find.text('Copy pairing code'), findsOneWidget);

      await h.close(tester);
    });
  });

  group('slow line', () {
    testWidgets('automatic: a file over the limit waits without asking', (
      tester,
    ) async {
      final h = await pumpApp(tester);

      // The seeded 1.2 GB file from the laptop (on the relay) is over the
      // 100 MB limit: nobody is asked, it waits for a faster line.
      final big = h.controller.items.whereType<FileItem>().firstWhere(
        (f) => f.size > 1000000000 && f.state == FileState.awaitingDirect,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Send now (slower)'), findsNothing);
      expect(_file(h, big.id).state, FileState.awaitingDirect);
      expect(
        find.textContaining('This file is too large for the current line'),
        findsOneWidget,
      );

      // The line gets faster: it starts by itself.
      h.backend.simulatePeerState(FakeBackend.laptopId, PeerConnection.direct);
      await tester.pump();
      await tester.pump();
      expect(_file(h, big.id).state, FileState.transferring);

      await h.close(tester);
    });

    testWidgets('automatic: a file within the limit goes over the relay', (
      tester,
    ) async {
      final h = await pumpApp(tester);
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        50 << 20,
      );
      await tester.pump();
      await tester.pump();
      await tester.pump();

      expect(find.text('Send now (slower)'), findsNothing);
      expect(_file(h, id).state, FileState.transferring);
      expect(_file(h, id).via, PeerConnection.relay);
      expect(find.textContaining('The line is slow right now'), findsWidgets);

      await h.close(tester);
    });

    testWidgets('the limit comes from a replaceable source', (tester) async {
      relayFileLimit = const _FixedLimit(10 << 20);
      addTearDown(() => relayFileLimit = const BuildRelayFileLimit());
      final h = await pumpApp(tester);
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        50 << 20,
      );
      await tester.pump();
      await tester.pump();
      expect(_file(h, id).state, FileState.awaitingDirect);

      await h.close(tester);
    });

    testWidgets('your own relay has no size limit', (tester) async {
      final h = await pumpApp(tester);
      await h.controller.updateConnection(
        server: ServerMode.custom,
        customUrl: 'https://relay.example.com',
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'movie.mkv',
        1500 << 20,
      );
      await tester.pump();
      await tester.pump();
      expect(_file(h, id).state, FileState.transferring);

      await h.close(tester);
    });

    testWidgets('"ask me each time" asks, and the answer is passed on', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        prefs: const ConnectionPrefs(rule: SlowLineRule.askLarge),
      );

      final asking = h.controller.items.whereType<FileItem>().singleWhere(
        (f) => f.state == FileState.awaitingRelayConfirm,
      );
      expect(find.text('Send now (slower)'), findsOneWidget);

      await tester.tap(find.text('Wait for a faster line'));
      await tester.pump();
      await tester.pump();
      expect(_file(h, asking.id).state, FileState.awaitingDirect);
      expect(find.text('Send now (slower)'), findsNothing);

      h.backend.simulatePeerState(FakeBackend.laptopId, PeerConnection.direct);
      await tester.pump();
      await tester.pump();
      expect(_file(h, asking.id).state, FileState.transferring);

      await h.close(tester);
    });
  });

  group('settings', () {
    testWidgets('one line by default; advanced settings start closed', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));

      expect(find.text('Automatic (recommended)'), findsOneWidget);
      expect(find.text('Use default'), findsNothing);
      expect(find.text('Connection server'), findsNothing);
      // No technical words before the advanced settings are opened.
      expect(find.textContaining('relay'), findsNothing);

      await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
      await tester.pump();
      // Only the slow-line rule has an "automatic"; the server list has
      // four fixed choices with FerryBeam's relay selected.
      expect(find.text('Automatic'), findsOneWidget);
      expect(find.text('FerryBeam relay'), findsOneWidget);
      expect(h.controller.connection!.server, ServerMode.official);
      ChoiceRow row(String key) => tester.widget(find.byKey(ValueKey(key)));
      expect(row('server-official').selected, isTrue);
      expect(row('server-irohPublic').selected, isFalse);
      expect(find.text('iroh public relays'), findsOneWidget);
      expect(find.text('Your own relay'), findsOneWidget);
      expect(find.text('None, local network only'), findsOneWidget);
      expect(find.text('Ask me each time'), findsOneWidget);
      expect(find.text('Never, only over a direct connection'), findsOneWidget);
      // Option names only, no relay host names.
      expect(find.textContaining('iroh.link'), findsNothing);

      await h.close(tester);
    });

    testWidgets('a changed advanced setting shows "Custom" and can be undone', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
      await tester.pump();

      final never = find.text('Never, only over a direct connection');
      await tester.ensureVisible(never);
      await tester.tap(never);
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      expect((await h.backend.settings()).relayPolicy, RelayPolicy.directOnly);
      expect(find.text('Custom'), findsOneWidget);

      await tester.ensureVisible(find.text('Use default'));
      await tester.tap(find.text('Use default'));
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      expect((await h.backend.settings()).relayPolicy, RelayPolicy.standard);
      expect(h.controller.connection!.isDefault, isTrue);
      expect(find.text('Automatic (recommended)'), findsOneWidget);

      await h.close(tester);
    });

    testWidgets('local network only greys the slow-line rule out and '
        'going back restores it', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await h.controller.updateConnection(
        server: ServerMode.official,
        rule: SlowLineRule.askLarge,
      );
      await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
      await tester.pump();

      final lan = find.text('None, local network only');
      await tester.ensureVisible(lan);
      await tester.tap(lan);
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      expect((await h.backend.settings()).relayPolicy, RelayPolicy.offline);
      expect(find.textContaining('is selected.'), findsOneWidget);

      // The rule cannot be changed while local only.
      final never = find.text('Never, only over a direct connection');
      await tester.ensureVisible(never);
      await tester.tap(never);
      await tester.pump();
      expect(h.controller.connection!.rule, SlowLineRule.askLarge);

      // Back online: "ask me" comes back.
      final auto = find.byKey(const ValueKey('server-official'));
      await tester.ensureVisible(auto);
      await tester.tap(auto);
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      expect((await h.backend.settings()).relayPolicy, RelayPolicy.standard);
      expect(h.controller.connection!.rule, SlowLineRule.askLarge);
      expect(h.controller.connection!.server, ServerMode.official);

      await h.close(tester);
    });

    testWidgets('a custom relay address is checked, tested, then applied', (
      tester,
    ) async {
      relayProber = (uri) async =>
          const RelayProbeOk(Duration(milliseconds: 42));
      addTearDown(() => relayProber = probeRelay);
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
      await tester.pump();

      await tester.ensureVisible(find.text('Your own relay'));
      await tester.tap(find.text('Your own relay'));
      await tester.pump();
      final field = find.byKey(const ValueKey('relay-custom-field'));
      expect(field, findsOneWidget);

      await tester.enterText(field, 'http://relay.example.com');
      await tester.ensureVisible(find.text('Use this address'));
      await tester.tap(find.text('Use this address'));
      await tester.pump();
      expect(find.textContaining('has to start with https://'), findsOneWidget);
      expect((await h.backend.settings()).relayUrl, isNull);

      await tester.enterText(field, 'https://relay.example.com');
      await tester.tap(find.text('Test connection'));
      await tester.pump();
      await tester.pump();
      expect(find.text('Reachable. It answered in 42 ms.'), findsOneWidget);

      await tester.tap(find.text('Use this address'));
      await tester.pump();
      // The fake backend has transfers running, so the switch is confirmed.
      expect(find.text('Switch relay now?'), findsOneWidget);
      await _confirmSwitchIfAsked(tester);
      expect(
        (await h.backend.settings()).relayUrl,
        'https://relay.example.com',
      );
      expect(h.controller.connection!.server, ServerMode.custom);

      await h.close(tester);
    });
  });

  group('connection diagnostics', () {
    testWidgets('advanced settings open it: relay, paths, log, copy', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
      await tester.pump();
      final entry = find.byKey(const ValueKey('open-diagnostics'));
      await tester.ensureVisible(entry);
      await tester.tap(entry);
      await tester.pumpAndSettle();
      await tester.pump();

      expect(find.text('Connection diagnostics'), findsOneWidget);
      expect(find.text('FerryBeam relay'), findsOneWidget);
      expect(find.text('Connected'), findsOneWidget);
      // One row per other device: path and round-trip time.
      expect(find.text('Pixel 8'), findsOneWidget);
      expect(find.text('Direct  3 ms'), findsOneWidget);
      expect(find.text('Relay  46 ms'), findsOneWidget);
      final log = tester.widget<SelectableText>(
        find.byKey(const ValueKey('diag-log')),
      );
      // Newest first.
      final lines = log.data!.split('\n');
      expect(lines.last, contains('network started'));
      expect(lines.first, contains('peer path'));

      await tester.tap(find.byKey(const ValueKey('diag-copy-log')));
      await tester.pump();
      expect(h.platform.copied, startsWith('2026-11-17'));
      expect(h.platform.copied, contains('home relay connected'));
      expect(find.text('Copied'), findsOneWidget);

      // Refreshed every few seconds.
      h.backend.relayReachable = false;
      await tester.pump(const Duration(seconds: 4));
      await tester.pump();
      expect(find.text('Not connected'), findsOneWidget);

      await h.close(tester);
    });

    testWidgets('local network only hides the relay rows', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final s = h.controller.settings!;
      await h.controller.updateSettings(
        s.copyWith(relayPolicy: RelayPolicy.offline),
      );
      await tester.pump();
      await tester.tap(find.byKey(const ValueKey('advanced-toggle')));
      await tester.pump();
      final entry = find.byKey(const ValueKey('open-diagnostics'));
      await tester.ensureVisible(entry);
      await tester.tap(entry);
      await tester.pumpAndSettle();
      expect(find.text('None, local network only'), findsWidgets);
      expect(find.byKey(const ValueKey('diag-relay-connected')), findsNothing);
      await h.close(tester);
    });
  });

  group('received files', () {
    FileItem byName(Harness h, String name) => h.controller.items
        .whereType<FileItem>()
        .singleWhere((f) => f.name == name);

    Future<void> tapFile(WidgetTester tester, Harness h, String name) async {
      final f = byName(h, name);
      await tester.ensureVisible(
        find.byKey(ValueKey('file-${f.id.author}-${f.id.seq}')),
      );
      await tester.pump();
      await tester.tap(find.byKey(ValueKey('file-${f.id.author}-${f.id.seq}')));
      await tester.pump();
      await tester.pump();
    }

    testWidgets('tapping a received document opens the system viewer', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      await tapFile(tester, h, 'review-deck-v3.pdf');
      expect(h.platform.previewed, [byName(h, 'review-deck-v3.pdf').localPath]);
      expect(find.byKey(const ValueKey('no-app-dialog')), findsNothing);
      await h.close(tester);
    });

    testWidgets('no app for the file: offers another app', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      h.platform.previewResult = OpenResult.noApp;
      await tapFile(tester, h, 'review-deck-v3.pdf');
      expect(find.byKey(const ValueKey('no-app-dialog')), findsOneWidget);
      await tester.tap(find.text('Open with another app'));
      await tester.pump();
      await tester.pump();
      expect(h.platform.openedWith, [
        byName(h, 'review-deck-v3.pdf').localPath,
      ]);
      await h.close(tester);
    });

    testWidgets('a picture opens in the viewer; arrows move between them', (
      tester,
    ) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      await tapFile(tester, h, 'IMG_20261114_164502.jpg');
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
      expect(h.platform.previewed, isEmpty);
      expect(find.textContaining('1 of 2'), findsOneWidget);

      await tester.tap(find.byTooltip('Next'));
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(find.textContaining('2 of 2'), findsOneWidget);
      // The timeline stays built behind the viewer; look inside it.
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('image-viewer')),
          matching: find.text('IMG_20261114_164519.jpg'),
        ),
        findsOneWidget,
      );

      await tester.sendKeyEvent(LogicalKeyboardKey.arrowLeft);
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(find.textContaining('1 of 2'), findsOneWidget);

      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(find.byKey(const ValueKey('image-viewer')), findsNothing);
      await h.close(tester);
    });

    testWidgets('save as on a computer copies the file and remembers it', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.platform.saveLocation = '/Users/me/Downloads/review-deck-v3.pdf';
      final file = byName(h, 'review-deck-v3.pdf');
      await _openEntryMenu(tester, file.id);
      expect(find.text('Save as…'), findsOneWidget);
      await _chooseFromMenu(tester, 'save');
      expect(h.platform.copiedOut, [
        (file.localPath!, '/Users/me/Downloads/review-deck-v3.pdf'),
      ]);
      expect(_file(h, file.id).exportedAt, isNotNull);
      expect(find.text('Saved'), findsOneWidget);
      // Small file: no offer to delete FerryBeam's copy.
      expect(find.byKey(const ValueKey('export-free-dialog')), findsNothing);
      await h.close(tester);
    });

    testWidgets('a cancelled save dialog changes nothing', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.platform.saveLocation = null;
      final file = byName(h, 'review-deck-v3.pdf');
      await _openEntryMenu(tester, file.id);
      await _chooseFromMenu(tester, 'save');
      expect(h.platform.copiedOut, isEmpty);
      expect(_file(h, file.id).exportedAt, isNull);
      await h.close(tester);
    });

    testWidgets('saving a big file on a phone offers to free the space', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      h.platform.phoneSaveResult = const PhoneSave(SavedTo.photos);
      final id = h.backend.simulateReceivedFile(
        FakeBackend.phoneId,
        'holiday.mp4',
        150 * 1024 * 1024,
        // Mid-timeline, clear of the composer at the bottom.
        at: DateTime.now().subtract(const Duration(hours: 3)),
      );
      await tester.pump();
      await tester.pump();
      await _openEntryMenu(tester, id);
      expect(find.text('Save'), findsOneWidget);
      await _chooseFromMenu(tester, 'save');
      expect(h.platform.savedToPhone, hasLength(1));
      expect(_file(h, id).exportedAt, isNotNull);
      expect(find.byKey(const ValueKey('export-free-dialog')), findsOneWidget);
      expect(
        find.text('Saved. Delete this file from FerryBeam to free up 150 MB?'),
        findsOneWidget,
      );
      await tester.tap(find.text('Delete from FerryBeam'));
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(_file(h, id).state, FileState.remote);
      expect(_file(h, id).localPath, isNull);
      expect(find.text('Deleted from FerryBeam'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('keep after a big export leaves the file alone', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      final id = h.backend.simulateReceivedFile(
        FakeBackend.phoneId,
        'big.zip',
        300 * 1024 * 1024,
        at: DateTime.now().subtract(const Duration(hours: 3)),
      );
      await tester.pump();
      await tester.pump();
      await _openEntryMenu(tester, id);
      await _chooseFromMenu(tester, 'save');
      await tester.tap(find.text('Keep'));
      await tester.pump();
      expect(_file(h, id).state, FileState.done);
      await h.close(tester);
    });

    testWidgets('Windows: a program is never opened with one click', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      final id = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'setup.exe',
        5 * 1024 * 1024,
      );
      await tester.pump();
      await tester.pump();
      await tester.ensureVisible(find.text('setup.exe'));
      await tester.pump();
      await tester.tap(find.byKey(ValueKey('file-${id.author}-${id.seq}')));
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('program-dialog')), findsOneWidget);
      expect(find.text('This file may be a program'), findsOneWidget);
      expect(h.platform.previewed, isEmpty);
      await tester.tap(
        find.descendant(
          of: find.byKey(const ValueKey('program-dialog')),
          matching: find.text('Cancel'),
        ),
      );
      await tester.pump();
      expect(h.platform.revealed, isEmpty);
      // "Show in folder" instead: the file is pointed at, still not opened.
      await tester.tap(find.byKey(ValueKey('file-${id.author}-${id.seq}')));
      await tester.pump();
      await tester.pump();
      await tester.tap(
        find.descendant(
          of: find.byKey(const ValueKey('program-dialog')),
          matching: find.text('Show in folder'),
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(h.platform.revealed, [_file(h, id).localPath]);
      expect(h.platform.previewed, isEmpty);
      expect(find.byKey(const ValueKey('program-dialog')), findsNothing);
      await h.close(tester);
      debugDefaultTargetPlatformOverride = null;
    });

    testWidgets(
      'Windows: a type only the system calls dangerous is not opened either',
      (tester) async {
        debugDefaultTargetPlatformOverride = TargetPlatform.windows;
        addTearDown(() => debugDefaultTargetPlatformOverride = null);
        final h = await pumpApp(tester, size: const Size(1200, 2400));
        // Not on FerryBeam's list; the native side (AssocIsDangerous)
        // refuses it.
        h.platform.previewResult = OpenResult.dangerous;
        h.platform.saveLocation = r'C:\Users\me\Downloads\tool.newtype';
        final id = h.backend.simulateReceivedFile(
          FakeBackend.laptopId,
          'tool.newtype',
          4096,
        );
        await tester.pump();
        await tester.pump();
        await tester.ensureVisible(find.text('tool.newtype'));
        await tester.pump();
        await tester.tap(find.byKey(ValueKey('file-${id.author}-${id.seq}')));
        await tester.pump();
        await tester.pump();
        expect(h.platform.previewed, hasLength(1), reason: 'asked natively');
        expect(find.byKey(const ValueKey('program-dialog')), findsOneWidget);
        // Saving a copy is still possible from the warning.
        await tester.tap(
          find.descendant(
            of: find.byKey(const ValueKey('program-dialog')),
            matching: find.text('Save as…'),
          ),
        );
        await tester.pump();
        await tester.pump();
        expect(h.platform.copiedOut, [
          (_file(h, id).localPath!, r'C:\Users\me\Downloads\tool.newtype'),
        ]);
        expect(h.platform.revealed, isEmpty);
        await h.close(tester);
        debugDefaultTargetPlatformOverride = null;
      },
    );

    testWidgets('Windows: "open with" refuses a program too', (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.windows;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.platform.openWithResult = OpenResult.dangerous;
      final cancelInDialog = find.descendant(
        of: find.byKey(const ValueKey('program-dialog')),
        matching: find.text('Cancel'),
      );
      final id = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'notes.newtype',
        4096,
      );
      await tester.pump();
      await tester.pump();
      final context = tester.element(
        find.byKey(ValueKey('file-${id.author}-${id.seq}')),
      );
      unawaited(FileActions.openWith(context, _file(h, id)));
      await tester.pump();
      await tester.pump();
      expect(h.platform.openedWith, hasLength(1));
      expect(find.byKey(const ValueKey('program-dialog')), findsOneWidget);
      await tester.tap(cancelInDialog);
      await tester.pump(const Duration(milliseconds: 400));
      // A listed program does not even reach the native side.
      final exe = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'run.ps1',
        4096,
      );
      await tester.pump();
      await tester.pump();
      final exeCard = tester.element(
        find.byKey(ValueKey('file-${exe.author}-${exe.seq}')),
      );
      unawaited(FileActions.openWith(exeCard, _file(h, exe)));
      await tester.pump();
      await tester.pump();
      expect(h.platform.openedWith, hasLength(1));
      expect(find.byKey(const ValueKey('program-dialog')), findsOneWidget);
      await tester.tap(cancelInDialog);
      await tester.pump(const Duration(milliseconds: 400));
      await h.close(tester);
      debugDefaultTargetPlatformOverride = null;
    });

    testWidgets('a file not received yet does not open', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'later.pdf',
        999 * 1024 * 1024 * 3,
      );
      await tester.pump();
      await tester.pump();
      await tester.ensureVisible(find.text('later.pdf'));
      await tester.pump();
      await tester.tap(find.byKey(ValueKey('file-${id.author}-${id.seq}')));
      await tester.pump();
      expect(h.platform.previewed, isEmpty);
      await h.close(tester);
    });
    testWidgets('a phone hands picked files to the core to keep', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      h.platform.filesToPick = ['/cache/abc/photo.jpg'];
      await tester.tap(find.byTooltip('Send files'));
      await tester.pumpAndSettle();
      if (h.platform.isAndroid) {
        // Android asks Photos or Files first.
        expect(find.text('Photos'), findsOneWidget);
        await tester.tap(find.text('Files'));
        await tester.pumpAndSettle();
      }
      expect(h.backend.movedPaths, ['/cache/abc/photo.jpg']);
      await h.close(tester);
    });

    testWidgets('a computer sends picked files from where they are', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.platform.filesToPick = ['/Users/me/report.pdf'];
      await tester.tap(find.byTooltip('Send files'));
      await tester.pump();
      await tester.pump();
      expect(h.backend.movedPaths, isEmpty);
      expect(
        h.controller.items.whereType<FileItem>().last.localPath,
        '/Users/me/report.pdf',
      );
      await h.close(tester);
    });
  });

  testWidgets('a picture too big to decode goes to the system viewer', (
    tester,
  ) async {
    debugSafeToDecode = (_) async => false;
    addTearDown(() => debugSafeToDecode = null);
    final h = await pumpApp(tester, size: const Size(1200, 2400));
    final photo = h.controller.items.whereType<FileItem>().firstWhere(
      (f) => f.name == 'IMG_20261114_164502.jpg',
    );
    await tester.tap(
      find.byKey(ValueKey('file-${photo.id.author}-${photo.id.seq}')),
    );
    await tester.pump();
    await tester.pump();
    expect(find.byKey(const ValueKey('image-viewer')), findsNothing);
    expect(h.platform.previewed, [photo.localPath]);
    await h.close(tester);
  });

  group('file names from other devices', () {
    test('direction controls are not shown', () {
      const name = 'invoice\u202Efdp.exe';
      expect(withoutBidiControls(name), 'invoicefdp.exe');
      expect(
        withoutBidiControls(
          'a\u200Eb\u200Fc\u202Ad\u202Be\u202Cf\u202Dg'
          '\u2066h\u2067i\u2068j\u2069k',
        ),
        'abcdefghijk',
      );
      expect(withoutBidiControls('照片 2026.jpg'), '照片 2026.jpg');
    });

    testWidgets('the timeline shows the name without direction controls', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'invoice\u202Efdp.exe',
        1000,
        at: DateTime.now().subtract(const Duration(hours: 3)),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('invoicefdp.exe'), findsOneWidget);
      expect(find.textContaining('\u202E'), findsNothing);
      await h.close(tester);
    });

    testWidgets('save as suggests the cleaned name of the file on disk', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      final id = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        '../report\u202Efdp.exe',
        1000,
        at: DateTime.now().subtract(const Duration(hours: 3)),
      );
      // What the core would have written to disk for that name.
      h.backend.simulateLocalPath(
        id,
        '/data/files/received/abc-9/report_fdp.exe',
      );
      await tester.pump();
      await tester.pump();
      await _openEntryMenu(tester, id);
      await _chooseFromMenu(tester, 'save');
      expect(h.platform.suggestedNames, ['report_fdp.exe']);
      await h.close(tester);
    });
  });

  group('storage', () {
    testWidgets('settings show the space used, no download folder', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await tester.pump();
      await tester.pump();
      expect(find.text('Storage'), findsOneWidget);
      // Seed: a 4.6 MB PDF and two photos of 3.1 and 2.8 MB.
      expect(find.text('FerryBeam is using 10.5 MB'), findsOneWidget);
      expect(find.textContaining('3 files'), findsOneWidget);
      expect(find.textContaining('free on this device'), findsNothing);
      expect(find.text('Save files to'), findsNothing);
      await h.close(tester);
    });

    testWidgets('clearing old files asks first, then frees them', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final old = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'old-scan.pdf',
        20 * 1024 * 1024,
        at: DateTime.now().subtract(const Duration(days: 45)),
      );
      await h.controller.refreshStorage();
      await tester.pump();
      await tester.pump();

      await tester.tap(find.byKey(const ValueKey('storage-clear-old')));
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-confirm')), findsOneWidget);
      expect(find.textContaining('This frees up 20.0 MB.'), findsOneWidget);

      // Cancel keeps everything.
      await tester.tap(find.text('Cancel'));
      await tester.pump();
      expect(_file(h, old).state, FileState.done);

      await tester.tap(find.byKey(const ValueKey('storage-clear-old')));
      await tester.pump();
      await tester.tap(find.text('Clear'));
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(_file(h, old).state, FileState.remote);
      expect(find.text('Freed up 20.0 MB'), findsOneWidget);
      // Recent files stay.
      expect(
        h.controller.items.whereType<FileItem>().where(
          (f) => f.state == FileState.done,
        ),
        hasLength(3),
      );
      await h.close(tester);
    });

    testWidgets('clearing saved files when none were saved says so', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await tester.pump();
      await tester.pump();
      await tester.tap(find.byKey(const ValueKey('storage-clear-saved')));
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-confirm')), findsNothing);
      expect(find.text("There's nothing to clear."), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('clearing saved files only touches saved ones', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final pdf = h.controller.items.whereType<FileItem>().singleWhere(
        (f) => f.name == 'review-deck-v3.pdf',
      );
      await h.controller.markExported(pdf.id);
      await tester.pump();
      await tester.pump();
      await tester.tap(find.byKey(const ValueKey('storage-clear-saved')));
      await tester.pump();
      expect(find.textContaining('This frees up 4.6 MB.'), findsOneWidget);
      await tester.tap(find.text('Clear'));
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(_file(h, pdf.id).state, FileState.remote);
      expect(
        h.controller.items.whereType<FileItem>().where(
          (f) => f.state == FileState.done,
        ),
        hasLength(2),
      );
      await h.close(tester);
    });

    testWidgets('a lot of space used: reminded once on the timeline', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      expect(find.byKey(const ValueKey('storage-banner')), findsNothing);
      h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'disk-image.iso',
        6 * 1024 * 1024 * 1024,
      );
      await h.controller.refreshStorage();
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-banner')), findsOneWidget);
      expect(find.textContaining('FerryBeam is using 6'), findsOneWidget);

      await tester.tap(find.text('Got it'));
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-banner')), findsNothing);

      // Still crowded, but already said once.
      await h.controller.refreshStorage();
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-banner')), findsNothing);
      await h.close(tester);
    });

    testWidgets('the core saying space is tight re-reads it', (tester) async {
      final h = await pumpApp(tester);
      h.backend
        ..volumeFree = 1
        ..volumeTotal = 100;
      h.backend.simulateStorageWarning();
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-banner')), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('low space on the device: reminded too', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.backend
        ..volumeFree = 5
        ..volumeTotal = 100;
      await h.controller.refreshStorage();
      await tester.pump();
      expect(find.byKey(const ValueKey('storage-banner')), findsOneWidget);
      expect(
        find.textContaining('This device is running out of space'),
        findsOneWidget,
      );
      await tester.tap(find.text('Clear up space'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.text('Storage'), findsOneWidget);
      await h.close(tester);
    });
  });

  group('server out of reach', () {
    Future<void> wait(WidgetTester tester, int seconds) async {
      for (var i = 0; i < seconds; i++) {
        await tester.pump(const Duration(seconds: 1));
      }
    }

    final banner = find.byKey(const ValueKey('relay-down-banner'));

    testWidgets('after 30 seconds the main screen says so, in plain words, '
        'until it is reachable again', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.backend.relayReachable = false;
      await wait(tester, 25);
      expect(banner, findsNothing, reason: 'not before 30 seconds');
      await wait(tester, 10);
      expect(banner, findsOneWidget);
      expect(
        find.text(
          "Can't reach the server. For now you can only share with "
          'devices on the same Wi-Fi.',
        ),
        findsOneWidget,
      );
      expect(find.textContaining('relay'), findsNothing);

      // The action opens the settings, where the connection choice is.
      await tester.tap(find.text('Check settings'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.text('Connection'), findsWidgets);

      h.backend.relayReachable = true;
      await wait(tester, 6);
      expect(h.controller.relayDown, isFalse);
      await h.close(tester);
    });

    testWidgets('never under local network only', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.backend.relayReachable = false;
      await h.controller.updateConnection(server: ServerMode.lanOnly);
      await wait(tester, 40);
      expect(h.controller.relayDown, isFalse);
      expect(banner, findsNothing);
      await h.close(tester);
    });
  });

  group('my link to the other devices', () {
    testWidgets('removed: a plain banner, content kept, add again', (
      tester,
    ) async {
      final h = await pumpApp(tester);
      final before = h.controller.items.length;
      h.backend.simulateError('removed_from_circle', 'removed by a member');
      await tester.pump();
      await tester.pump();

      expect(
        find.textContaining('no longer linked with your other devices'),
        findsOneWidget,
      );
      expect(h.controller.items.length, before, reason: 'content kept');
      // No raw code or English core message on screen.
      expect(find.textContaining('removed_from_circle'), findsNothing);
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('circle-banner')),
          matching: find.text('Add a device'),
        ),
        findsOneWidget,
      );
      await tester.tap(find.text('Got it'));
      await tester.pump();
      expect(find.byKey(const ValueKey('circle-banner')), findsNothing);

      await h.close(tester);
    });

    testWidgets('not recognised: suggests adding it again', (tester) async {
      final h = await pumpApp(tester);
      h.backend.simulateError('not_recognized', 'rejected, no proof');
      await tester.pump();
      await tester.pump();
      expect(
        find.textContaining('no longer recognise this one'),
        findsOneWidget,
      );
      await h.close(tester);
    });

    testWidgets('records that do not match: one-step removal', (tester) async {
      final h = await pumpApp(tester);
      final prefix = FakeBackend.laptopId.substring(0, 10);
      h.backend.simulateError(
        'member_forked',
        'member $prefix signed two different operations',
      );
      await tester.pump();
      await tester.pump();
      expect(find.textContaining('do not match'), findsOneWidget);
      final remove = find.textContaining('Remove Work laptop');
      expect(remove, findsOneWidget);

      await tester.tap(remove);
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 100));
      expect(h.controller.circle!.member(FakeBackend.laptopId), isNull);
      expect(find.text('Work laptop removed'), findsOneWidget);

      await h.close(tester);
    });

    testWidgets('leaving: says so and does not send', (tester) async {
      final h = await pumpApp(tester);
      final circle = h.controller.circle!;
      h.controller.circle = Circle(
        id: circle.id,
        members: circle.members,
        leaving: true,
      );
      h.controller.dismissAlert(); // notifies listeners
      await tester.pump();
      expect(find.textContaining('being disconnected'), findsOneWidget);

      final before = h.controller.items.length;
      await tester.enterText(find.byType(TextField), 'not now');
      await tester.pump();
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(h.controller.items.length, before);
      expect(find.textContaining('nothing can be sent'), findsWidgets);

      await h.close(tester);
    });
  });

  group('entry menus', () {
    FileItem fileNamed(Harness h, String name) => h.controller.items
        .whereType<FileItem>()
        .singleWhere((f) => f.name == name);
    TextItem firstText(Harness h) =>
        h.controller.items.whereType<TextItem>().first;

    testWidgets('computer: "…" opens the menu at once; a right-click inside '
        'an entry does not', (tester) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      // No copy or save buttons on the entries themselves.
      expect(find.byTooltip('Copy'), findsNothing);
      final deck = fileNamed(h, 'review-deck-v3.pdf');
      expect(
        find.descendant(
          of: _fileCard(deck.id),
          matching: find.text('Save as…'),
        ),
        findsNothing,
      );

      final text = firstText(h);
      await _openEntryMenu(tester, text.id);
      // A plain menu, not a sheet, and it does not animate.
      expect(find.byType(BottomSheet), findsNothing);
      expect(_menuRouteDuration(tester), Duration.zero);
      expect(_menuActions(tester), ['copy', 'delete']);
      await _chooseFromMenu(tester, 'copy');
      expect(h.platform.copied, text.text);
      expect(find.text('Copied'), findsOneWidget);

      await _openEntryMenu(tester, deck.id);
      expect(_menuActions(tester), ['save', 'openWith', 'delete']);
      expect(find.text('Save as…'), findsOneWidget);
      expect(find.text('Open with another app'), findsOneWidget);
      await _chooseFromMenu(tester, 'openWith');
      expect(h.platform.openedWith, [deck.localPath]);

      final photo = fileNamed(h, 'IMG_20261114_164502.jpg');
      await _openEntryMenu(tester, photo.id);
      expect(_menuActions(tester), ['copyImage', 'save', 'openWith', 'delete']);
      expect(find.text('Copy image'), findsOneWidget);
      await _closeMenu(tester, desktop: true);

      // Sent from here: nothing to save.
      final sent = fileNamed(h, 'quarterly-report.xlsx');
      await _openEntryMenu(tester, sent.id);
      expect(_menuActions(tester), ['delete']);
      await _closeMenu(tester, desktop: true);

      // A right-click inside an entry opens no menu of ours.
      for (final entry in [_textCard(text.id), _fileCard(deck.id)]) {
        await _rightClick(tester, entry);
        expect(_menuActions(tester), isEmpty);
      }

      // A left click still opens the file.
      await tester.tap(_fileCard(deck.id));
      await tester.pump();
      await tester.pump();
      expect(h.platform.previewed, [deck.localPath]);
      await h.close(tester);
    });

    testWidgets('phone: "…" opens a sheet from the bottom; a long-press '
        'inside an entry does not', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      expect(find.byTooltip('Copy'), findsNothing);

      final text = firstText(h);
      await _openEntryMenu(tester, text.id);
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(_menuActions(tester), ['copy', 'delete']);
      expect(find.byKey(const ValueKey('menu-cancel')), findsOneWidget);
      await _chooseFromMenu(tester, 'copy');
      expect(h.platform.copied, text.text);
      expect(find.byType(BottomSheet), findsNothing);

      final deck = fileNamed(h, 'review-deck-v3.pdf');
      await _openEntryMenu(tester, deck.id);
      expect(_menuActions(tester), ['save', 'openWith', 'delete']);
      expect(find.text('Save'), findsOneWidget);
      await _closeMenu(tester, desktop: false);
      expect(find.byType(BottomSheet), findsNothing);

      // A long-press on a file opens nothing of ours.
      await tester.longPress(_fileCard(deck.id));
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.byType(BottomSheet), findsNothing);
      expect(_menuActions(tester), isEmpty);

      // On a text it selects a word and shows the text's own menu.
      await tester.longPress(
        find.descendant(
          of: _textCard(text.id),
          matching: find.byType(SelectableText),
        ),
      );
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.byType(BottomSheet), findsNothing);
      expect(_menuActions(tester), isEmpty);
      expect(find.byType(AdaptiveTextSelectionToolbar), findsOneWidget);
      await tester.tapAt(const Offset(10, 10));
      await tester.pump(const Duration(milliseconds: 400));

      // Delete asks first, then removes the entry.
      await _openEntryMenu(tester, deck.id);
      await _chooseFromMenu(tester, 'delete');
      expect(find.byType(AlertDialog), findsOneWidget);
      await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(h.controller.items.any((i) => i.id == deck.id), isFalse);
      await h.close(tester);
    });

    testWidgets('copy image puts the picture on the clipboard and says so', (
      tester,
    ) async {
      var safe = true;
      debugSafeToDecode = (_) async => safe;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      final photo = fileNamed(h, 'IMG_20261114_164502.jpg');

      await _openEntryMenu(tester, photo.id);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, [photo.localPath]);
      expect(find.text('Image copied'), findsOneWidget);

      // The system refused.
      h.platform.copyImageResult = false;
      await _openEntryMenu(tester, photo.id);
      await _chooseFromMenu(tester, 'copyImage');
      expect(find.text("This picture couldn't be copied."), findsOneWidget);

      // Too big to decode here: not even tried on a computer.
      safe = false;
      h.platform.copiedImages.clear();
      await _openEntryMenu(tester, photo.id);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, isEmpty);
      expect(find.text("This picture couldn't be copied."), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('Android copies a picture without decoding it', (tester) async {
      debugSafeToDecode = (_) async => false;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      final photo = fileNamed(h, 'IMG_20261114_164502.jpg');
      await _openEntryMenu(tester, photo.id);
      expect(_menuActions(tester), ['copyImage', 'save', 'openWith', 'delete']);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, [photo.localPath]);
      expect(find.text('Image copied'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('the hand pointer over clickable things on a computer', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      final mouse = await tester.createGesture(
        kind: PointerDeviceKind.mouse,
        pointer: 1,
      );
      await mouse.addPointer(location: Offset.zero);
      addTearDown(mouse.removePointer);
      Future<MouseCursor?> cursorOver(Finder target) async {
        await tester.ensureVisible(target);
        await tester.pump();
        await mouse.moveTo(tester.getCenter(target));
        await tester.pump();
        return RendererBinding.instance.mouseTracker.debugDeviceActiveCursor(1);
      }

      final deck = fileNamed(h, 'review-deck-v3.pdf');
      expect(await cursorOver(_fileCard(deck.id)), SystemMouseCursors.click);
      expect(
        await cursorOver(find.byTooltip('Send files')),
        SystemMouseCursors.click,
      );
      expect(
        await cursorOver(find.text('Settings').first),
        SystemMouseCursors.click,
      );
      await mouse.moveTo(Offset.zero);
      await tester.pump();
      await h.close(tester);
    });
  });

  group('image viewer', () {
    FileItem photoOf(Harness h) => h.controller.items
        .whereType<FileItem>()
        .firstWhere((f) => f.name == 'IMG_20261114_164502.jpg');

    Future<void> openPicture(WidgetTester tester, Harness h) async {
      final photo = photoOf(h);
      await tester.ensureVisible(_fileCard(photo.id));
      await tester.pump();
      await tester.tap(_fileCard(photo.id));
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
    }

    Future<void> settle(WidgetTester tester) async {
      for (var i = 0; i < 12; i++) {
        await tester.pump(const Duration(milliseconds: 60));
      }
    }

    Future<void> doubleTapAt(WidgetTester tester, Offset at) async {
      await tester.tapAt(at);
      await tester.pump(const Duration(milliseconds: 60));
      await tester.tapAt(at);
      await settle(tester);
    }

    testWidgets('a tap on the picture closes it, but not while zoomed in', (
      tester,
    ) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      // Clear of the top bar and the arrows.
      const spot = Offset(400, 1500);

      await openPicture(tester, h);
      await tester.tapAt(spot);
      await settle(tester);
      expect(find.byKey(const ValueKey('image-viewer')), findsNothing);

      await openPicture(tester, h);
      // A double tap zooms in and does not close.
      await doubleTapAt(tester, spot);
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
      // Zoomed in: a tap does nothing.
      await tester.tapAt(spot);
      await settle(tester);
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
      // Back out: a tap closes again.
      await doubleTapAt(tester, spot);
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
      await tester.tapAt(spot);
      await settle(tester);
      expect(find.byKey(const ValueKey('image-viewer')), findsNothing);
      await h.close(tester);
    });

    testWidgets('computer: right-click on the picture opens its menu at once', (
      tester,
    ) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      await openPicture(tester, h);
      await _rightClick(
        tester,
        find.byKey(const ValueKey('image-viewer-picture')),
      );
      expect(find.byType(BottomSheet), findsNothing);
      expect(_menuRouteDuration(tester), Duration.zero);
      expect(_menuActions(tester), ['copyImage', 'save', 'openWith', 'delete']);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, [photoOf(h).localPath]);
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('image-viewer')),
          matching: find.text('Image copied'),
        ),
        findsOneWidget,
      );
      // The menu did not close the viewer.
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);

      // The "…" in the top bar opens the same menu.
      await tester.tap(find.byKey(const ValueKey('image-viewer-more')));
      await tester.pump();
      expect(_menuActions(tester), ['copyImage', 'save', 'openWith', 'delete']);
      await _chooseFromMenu(tester, 'save');
      expect(h.platform.suggestedNames, ['IMG_20261114_164502.jpg']);
      await h.close(tester);
    });

    testWidgets('phone: long-press opens the picture\'s menu as a sheet; a '
        'swipe down closes the picture', (tester) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
      );
      const spot = Offset(210, 1200);
      await openPicture(tester, h);
      await tester.longPressAt(spot);
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(_menuActions(tester), ['copyImage', 'save', 'openWith', 'delete']);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, [photoOf(h).localPath]);
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);

      // A short drag springs back.
      await tester.timedDragFrom(
        spot,
        const Offset(0, 60),
        const Duration(milliseconds: 400),
      );
      await settle(tester);
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
      // A long one closes.
      await tester.timedDragFrom(
        spot,
        const Offset(0, 300),
        const Duration(milliseconds: 300),
      );
      await settle(tester);
      expect(find.byKey(const ValueKey('image-viewer')), findsNothing);
      await h.close(tester);
    });
  });

  group('composer keys', () {
    testWidgets('computer: Enter sends, Shift+Enter is a new line, Enter '
        'while an input method is composing is not a send', (tester) async {
      final h = await pumpApp(tester);
      final field = find.byType(TextField);
      bool sent(String text) =>
          h.controller.items.any((i) => i is TextItem && i.text == text);

      await tester.enterText(field, 'first line');
      await tester.pump();
      // The system's text input adds the line break for an Enter the app
      // lets through, but only for a multiline field with this action.
      final args = tester.testTextInput.setClientArgs!;
      expect(args['inputAction'], 'TextInputAction.newline');
      expect((args['inputType'] as Map)['name'], 'TextInputType.multiline');

      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      final shiftEnter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.pump();
      expect(shiftEnter, isFalse, reason: 'left to the text input');
      expect(sent('first line'), isFalse);

      // What the text input does with it.
      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: 'first line\nni',
          selection: TextSelection.collapsed(offset: 13),
          composing: TextRange(start: 11, end: 13),
        ),
      );
      await tester.pump();
      // "ni" is still being composed: Enter belongs to the input method.
      final composingEnter = await tester.sendKeyEvent(
        LogicalKeyboardKey.enter,
      );
      await tester.pump();
      expect(composingEnter, isFalse);
      expect(sent('first line\nni'), isFalse);

      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: 'first line\n你',
          selection: TextSelection.collapsed(offset: 12),
        ),
      );
      await tester.pump();
      final enter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      await tester.pump();
      expect(enter, isTrue);
      expect(sent('first line\n你'), isTrue);
      expect(tester.widget<TextField>(field).controller!.text, isEmpty);
      await h.close(tester);
    });
  });

  testWidgets('phone layout uses a bottom bar and still shows routes', (
    tester,
  ) async {
    final h = await pumpApp(tester, size: const Size(420, 900), desktop: false);

    expect(find.byType(NavigationBar), findsOneWidget);
    expect(find.text('Connected'), findsWidgets);

    await tester.tap(find.text('Devices'));
    await tester.pump();
    expect(find.text('Add a device'), findsOneWidget);

    await h.close(tester);
  });
}

/// The fake backend always has transfers running, so switching asks first.
Future<void> _confirmSwitchIfAsked(WidgetTester tester) async {
  final button = find.text('Switch');
  if (button.evaluate().isNotEmpty) {
    await tester.tap(button);
    await tester.pump();
    await tester.pump();
  }
}

Finder _fileCard(ItemId id) =>
    find.byKey(ValueKey('file-${id.author}-${id.seq}'));

Finder _textCard(ItemId id) =>
    find.byKey(ValueKey('text-${id.author}-${id.seq}'));

/// Opens a timeline entry's menu with its "…" button.
Future<void> _openEntryMenu(WidgetTester tester, ItemId id) async {
  final more = find.byKey(ValueKey('more-${id.author}-${id.seq}'));
  await tester.ensureVisible(more);
  await tester.pump();
  await tester.tap(more);
  await tester.pump();
  // A phone's sheet slides up; a computer's menu is there at once.
  await tester.pump(const Duration(milliseconds: 400));
}

/// A right-click (press and release of the secondary mouse button).
Future<void> _rightClick(WidgetTester tester, Finder target) async {
  await tester.ensureVisible(target);
  await tester.pump();
  final gesture = await tester.startGesture(
    tester.getCenter(target),
    kind: PointerDeviceKind.mouse,
    buttons: kSecondaryMouseButton,
  );
  await gesture.up();
  await gesture.removePointer();
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}

bool _isMenuItem(Widget w) =>
    w.key is ValueKey<String> &&
    (w.key! as ValueKey<String>).value.startsWith('menu-') &&
    (w.key! as ValueKey<String>).value != 'menu-cancel';

/// The actions in the open menu, in order.
List<String> _menuActions(WidgetTester tester) => [
  for (final element in find.byWidgetPredicate(_isMenuItem).evaluate())
    (element.widget.key! as ValueKey<String>).value.substring('menu-'.length),
];

/// How long the open menu takes to appear.
Duration _menuRouteDuration(WidgetTester tester) {
  final item = find.byWidgetPredicate(_isMenuItem).first;
  final route = ModalRoute.of(tester.element(item))! as TransitionRoute;
  return route.transitionDuration;
}

Future<void> _chooseFromMenu(WidgetTester tester, String action) async {
  await tester.tap(find.byKey(ValueKey('menu-$action')));
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}

/// Escape on a computer; Cancel on a phone's sheet.
Future<void> _closeMenu(WidgetTester tester, {required bool desktop}) async {
  if (desktop) {
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
  } else {
    await tester.tap(find.byKey(const ValueKey('menu-cancel')));
  }
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}

FileItem _file(Harness h, ItemId id) =>
    h.controller.items.whereType<FileItem>().singleWhere((f) => f.id == id);

class _FixedLimit implements RelayFileLimit {
  const _FixedLimit(this.bytes);

  final int bytes;

  @override
  int? maxBytes(ServerMode server) => bytes;
}
