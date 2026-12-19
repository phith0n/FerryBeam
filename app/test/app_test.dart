import 'dart:async';

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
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
  int tab = 0,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);

  final backend = FakeBackend(autoSimulate: false);
  final controller = AppController(backend);
  final platform = NoopPlatformServices(
    isDesktop: desktop,
    isAndroid: !desktop,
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
      expect(find.text('Direct'), findsWidgets);
      expect(find.text('Relay'), findsWidgets);
      expect(find.text('Offline'), findsWidgets);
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

    testWidgets('a large file on the relay asks, and the answer is passed on', (
      tester,
    ) async {
      final h = await pumpApp(tester);

      // The seeded 1.2 GB file comes from the laptop, which is on the relay.
      final asking = h.controller.items.whereType<FileItem>().singleWhere(
        (f) => f.state == FileState.awaitingRelayConfirm,
      );
      expect(find.text('Use the relay'), findsOneWidget);

      await tester.tap(find.text('Wait for direct'));
      await tester.pump();
      await tester.pump();

      final after = h.controller.items.whereType<FileItem>().singleWhere(
        (f) => f.id == asking.id,
      );
      expect(after.state, FileState.awaitingDirect);
      expect(find.text('Use the relay'), findsNothing);

      // The path turns direct: the transfer starts without being asked.
      h.backend.simulatePeerState(FakeBackend.laptopId, PeerConnection.direct);
      await tester.pump();
      await tester.pump();
      expect(
        h.controller.items
            .whereType<FileItem>()
            .singleWhere((f) => f.id == asking.id)
            .state,
        FileState.transferring,
      );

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
      await tester.tap(find.text('Cancel'));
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
      expect(find.text('Copy ticket'), findsOneWidget);

      await h.close(tester);
    });
  });

  group('settings', () {
    testWidgets('changing the relay policy reaches the backend', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2);

      await tester.tap(find.text('Files only on a direct connection'));
      await tester.pump();

      expect((await h.backend.settings()).relayPolicy, RelayPolicy.directOnly);

      await h.close(tester);
    });
  });

  testWidgets('phone layout uses a bottom bar and still shows routes', (
    tester,
  ) async {
    final h = await pumpApp(tester, size: const Size(420, 900), desktop: false);

    expect(find.byType(NavigationBar), findsOneWidget);
    expect(find.text('Direct'), findsWidgets);

    await tester.tap(find.text('Devices'));
    await tester.pump();
    expect(find.text('Add a device'), findsOneWidget);

    await h.close(tester);
  });
}
