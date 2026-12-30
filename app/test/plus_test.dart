import 'dart:async';

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/ui/settings/plus_page.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

const _row = ValueKey('open-plus');
const _field = ValueKey('plus-code');
const _enter = ValueKey('plus-enter-code');
const _button = ValueKey('plus-activate');

/// The app on its settings page.
Future<(FakeBackend, AppController)> _pump(
  WidgetTester tester, {
  bool ios = false,
}) async {
  tester.view.physicalSize = const Size(420, 2400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final backend = FakeBackend(autoSimulate: false);
  final controller = AppController(backend);
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: NoopPlatformServices(isAndroid: !ios, isIOS: ios),
      options: const LaunchOptions(locale: Locale('en'), tab: 2),
    ),
  );
  unawaited(
    controller.init(
      const NodeConfig(
        dataDir: '',
        deviceName: 'Test phone',
        platform: DevicePlatform.android,
      ),
    ),
  );
  for (var i = 0; i < 8; i++) {
    await tester.pump();
  }
  expect(controller.ready, isTrue);
  return (backend, controller);
}

Future<void> _close(
  WidgetTester tester,
  FakeBackend backend,
  AppController controller,
) async {
  await tester.pumpWidget(const SizedBox());
  controller.dispose();
  await backend.shutdown();
}

Plan _plan(DateTime until) => Plan(expiresAt: until, relayFileCap: 2 << 30);

void main() {
  test('who sees FerryBeam Plus, and who can enter a code', () {
    for (final official in [false, true]) {
      for (final covered in [false, true]) {
        expect(
          PlusAccess.decide(official: official, ios: false, covered: covered),
          official ? PlusAccess.full : PlusAccess.hidden,
        );
        expect(
          PlusAccess.decide(official: official, ios: true, covered: covered),
          official && covered ? PlusAccess.statusOnly : PlusAccess.hidden,
        );
      }
    }
  });

  testWidgets('a code: refused, not reachable, then accepted', (tester) async {
    final (backend, controller) = await _pump(tester);
    await tester.tap(find.byKey(_row));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('plus-status')), findsNothing);
    expect(find.byKey(_field), findsNothing);
    await tester.tap(find.byKey(_enter));
    await tester.pumpAndSettle();
    expect(find.text('Turn on Plus'), findsOneWidget);

    Future<void> enter(String code) async {
      await tester.enterText(find.byKey(_field), code);
      await tester.pump();
      await tester.tap(find.byKey(_button));
      await tester.pumpAndSettle();
    }

    backend.redeemError = 'invalid_code';
    await enter('ABCD');
    expect(find.textContaining('This code isn’t valid'), findsOneWidget);
    backend.redeemError = 'network';
    await enter('ABCE');
    expect(find.textContaining('couldn’t be checked'), findsOneWidget);
    expect(controller.plan, isNull);

    backend.redeemError = null;
    await enter('ABCF');
    expect(controller.plan, isNotNull);
    // The sheet closes; the page shows the plan and says so once.
    expect(find.byKey(_field), findsNothing);
    expect(find.byKey(const ValueKey('plus-status')), findsOneWidget);
    expect(find.textContaining('Active until'), findsOneWidget);
    expect(find.text('Files up to 2 GB'), findsOneWidget);
    expect(find.textContaining('Your other devices'), findsOneWidget);
    expect(find.byIcon(Icons.bolt_rounded), findsNothing);
    await tester.pump(const Duration(seconds: 2));
    await tester.pumpAndSettle();
    expect(find.byIcon(Icons.bolt_rounded), findsOneWidget);

    // Another code extends it.
    final until = controller.plan!.expiresAt;
    await tester.tap(find.byKey(_enter));
    await tester.pumpAndSettle();
    expect(find.text('Another code extends the time.'), findsOneWidget);
    await enter('ABCG');
    expect(controller.plan!.expiresAt.isAfter(until), isTrue);

    // The confirmation is gone the next time the page opens.
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(_row));
    await tester.pumpAndSettle();
    expect(find.textContaining('Your other devices'), findsNothing);
    await _close(tester, backend, controller);
  });

  testWidgets('the row and the size limit follow the plan', (tester) async {
    final (backend, controller) = await _pump(tester);
    expect(find.textContaining('larger than 100 MB'), findsOneWidget);

    backend.simulatePlan(_plan(DateTime(2100, 3, 5)));
    await tester.pumpAndSettle();
    expect(find.text('Active until Mar 5, 2100'), findsOneWidget);
    expect(find.textContaining('larger than 2 GB'), findsOneWidget);

    // One that has ended counts as none.
    backend.simulatePlan(_plan(DateTime(2020)));
    await tester.pumpAndSettle();
    expect(find.textContaining('Active until'), findsNothing);
    expect(find.textContaining('larger than 100 MB'), findsOneWidget);

    await _close(tester, backend, controller);
  });

  testWidgets('the row shows only with both official servers', (tester) async {
    final (backend, controller) = await _pump(tester);
    for (final server in ServerMode.values) {
      await controller.updateConnection(
        server: server,
        customUrl: 'https://my.relay.example',
      );
      await tester.pumpAndSettle();
      expect(
        find.byKey(_row),
        server == ServerMode.official ? findsOneWidget : findsNothing,
        reason: server.name,
      );
    }

    // Official connection, custom mailbox server.
    await controller.updateConnection(server: ServerMode.official);
    await controller.updateSettings(
      controller.settings!.copyWith(serverUrl: 'https://my.server.example'),
    );
    await tester.pumpAndSettle();
    expect(controller.connection!.server, ServerMode.official);
    expect(find.byKey(_row), findsNothing);
    await _close(tester, backend, controller);
  });

  testWidgets('iPhone: nothing without a plan, no code field with one', (
    tester,
  ) async {
    final (backend, controller) = await _pump(tester, ios: true);
    expect(find.byKey(_row), findsNothing);

    backend.simulatePlan(_plan(DateTime(2100, 3, 5)));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(_row));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('plus-status')), findsOneWidget);
    expect(find.byKey(_field), findsNothing);
    expect(find.byKey(_enter), findsNothing);
    await _close(tester, backend, controller);
  });
}
