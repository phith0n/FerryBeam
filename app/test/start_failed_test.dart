// The start page when the node cannot start: which error codes offer to
// clear this device's data, and how. The macOS key-protection codes come
// from rust/src/keys.rs (docs/development/platform-notes.md, macOS):
//
// * keychain_unavailable: explanation, never a reset (the keychain itself is
//   unusable; clearing would not help);
// * identity_key_mismatch: explanation and "start over as a new device",
//   behind a confirmation that spells out the consequences;
// * storage / key_protector: the general "clear this device's data".
import 'dart:async';
import 'dart:io';

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/theme/theme.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

/// Fails to start with [code] until [failures] attempts have been made.
class _FailingBackend extends FakeBackend {
  _FailingBackend(this.code, {this.failures = 1 << 30})
    : super(autoSimulate: false, seed: false);

  final String code;
  final int failures;
  int starts = 0;

  @override
  Future<void> start(NodeConfig config) async {
    starts++;
    if (starts <= failures) throw BackendException(code, 'raw $code');
    await super.start(config);
  }
}

Future<(AppController, Directory)> _pump(
  WidgetTester tester,
  _FailingBackend backend, {
  String locale = 'en',
}) async {
  tester.view.physicalSize = const Size(1200, 900);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final dir = (await tester.runAsync(
    () => Directory.systemTemp.createTemp('fb-start-failed'),
  ))!;
  addTearDown(() async {
    if (await dir.exists()) await dir.delete(recursive: true);
  });
  await tester.runAsync(
    () => File('${dir.path}/identity.key').writeAsString('sealed'),
  );
  final controller = AppController(backend);
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: NoopPlatformServices(isDesktop: true),
      options: LaunchOptions(
        locale: locale == 'zh-Hant'
            ? const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant')
            : Locale(locale),
      ),
    ),
  );
  unawaited(
    controller
        .init(
          NodeConfig(
            dataDir: dir.path,
            deviceName: 'Test Mac',
            platform: DevicePlatform.macos,
          ),
        )
        .then((_) {}, onError: (Object _) {}),
  );
  for (var i = 0; i < 5; i++) {
    await tester.pump();
  }
  return (controller, dir);
}

void main() {
  group('keychain_unavailable', () {
    for (final (locale, text) in [
      ('en', 'Mac’s keychain'),
      ('zh', 'Mac 的钥匙串'),
      ('ja', 'Mac のキーチェーン'),
      ('zh-Hant', 'Mac 的鑰匙圈'),
    ]) {
      testWidgets('explains and never offers a reset ($locale)', (
        tester,
      ) async {
        await _pump(
          tester,
          _FailingBackend('keychain_unavailable'),
          locale: locale,
        );
        expect(find.textContaining(text), findsOneWidget);
        expect(find.byType(FilledButton), findsNothing);
      });
    }
  });

  group('identity_key_mismatch', () {
    for (final (locale, text, button) in [
      ('en', 'keychain is reset', 'start over as a new device'),
      ('zh', '重置此 Mac 的钥匙串', '作为新设备重新开始'),
      ('ja', 'Mac のキーチェーンをリセット', 'FerryBeam のデータを消去してやり直す'),
      ('zh-Hant', '重設此 Mac 的鑰匙圈', '作為新裝置重新開始'),
    ]) {
      testWidgets('explains and offers to start over ($locale)', (
        tester,
      ) async {
        await _pump(
          tester,
          _FailingBackend('identity_key_mismatch'),
          locale: locale,
        );
        expect(find.textContaining(text), findsOneWidget);
        expect(find.byType(FilledButton), findsOneWidget);
        expect(
          find.descendant(
            of: find.byType(FilledButton),
            matching: find.textContaining(button),
          ),
          findsOneWidget,
        );
      });
    }

    testWidgets('Japanese reset explains the scope before erasing data', (
      tester,
    ) async {
      final backend = _FailingBackend('identity_key_mismatch');
      final (_, dir) = await _pump(tester, backend, locale: 'ja');
      await tester.tap(find.byType(FilledButton));
      await tester.pumpAndSettle();
      expect(find.text('新しいデバイスとしてやり直しますか？'), findsOneWidget);
      expect(find.textContaining('この操作は取り消せません。'), findsOneWidget);
      expect(find.textContaining('ほかの場所に保存したファイルは残ります。'), findsOneWidget);
      expect(find.textContaining('再度ペアリングが必要です。'), findsOneWidget);
      await tester.tap(find.text('キャンセル'));
      await tester.pumpAndSettle();
      expect(backend.starts, 1);
      expect(File('${dir.path}/identity.key').existsSync(), isTrue);
    });

    testWidgets('cancelling the confirmation keeps the data', (tester) async {
      final backend = _FailingBackend('identity_key_mismatch');
      final (_, dir) = await _pump(tester, backend);
      await tester.tap(find.byType(FilledButton));
      await tester.pumpAndSettle();
      expect(find.text('Start over as a new device?'), findsOneWidget);
      expect(
        find.textContaining('pair this device with your other devices again'),
        findsOneWidget,
      );
      expect(
        find.textContaining('and received files. This can’t be undone.'),
        findsOneWidget,
      );
      expect(
        find.textContaining('remove this device from the device list'),
        findsOneWidget,
      );
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(backend.starts, 1);
      expect(File('${dir.path}/identity.key').existsSync(), isTrue);
    });

    testWidgets('confirming clears the data and starts as a new device', (
      tester,
    ) async {
      final backend = _FailingBackend('identity_key_mismatch', failures: 1);
      final (controller, dir) = await _pump(tester, backend);
      await tester.tap(find.byType(FilledButton));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Clear and start over'));
      // Deleting the directory is real file I/O: let it run, then let the
      // controller continue in the test zone, until the second start.
      for (var i = 0; i < 100 && backend.starts < 2; i++) {
        await tester.runAsync(
          () => Future<void>.delayed(const Duration(milliseconds: 10)),
        );
        await tester.pump();
      }
      for (var i = 0; i < 5; i++) {
        await tester.pump();
      }
      expect(dir.existsSync(), isFalse);
      expect(backend.starts, 2);
      expect(controller.ready, isTrue);
      // Let the fake node finish its start-up, then stop its timers (same
      // as the harness in app_test.dart).
      await tester.pump(const Duration(seconds: 5));
      await tester.pumpWidget(const SizedBox());
      controller.dispose();
      await backend.shutdown();
    });
  });

  testWidgets('key_protector keeps the general reset', (tester) async {
    await _pump(tester, _FailingBackend('key_protector'));
    expect(
      find.widgetWithText(
        FilledButton,
        'Clear this device’s data and start over',
      ),
      findsOneWidget,
    );
    await tester.tap(find.byType(FilledButton));
    await tester.pumpAndSettle();
    expect(find.text('Clear this device’s data?'), findsOneWidget);
    // Says plainly that received files go too, for good; the same wording on
    // every platform, with a danger-coloured confirm button.
    expect(
      find.textContaining(
        'and received files. This can’t be undone. Files you '
        'saved elsewhere aren’t affected.',
      ),
      findsOneWidget,
    );
    final confirm = tester.widget<FilledButton>(
      find.byKey(const ValueKey('reset-confirm')),
    );
    final context = tester.element(find.byKey(const ValueKey('reset-confirm')));
    expect(confirm.style?.backgroundColor?.resolve({}), context.fb.danger);
  });
}
