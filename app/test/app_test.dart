import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/relay_limits.dart';
import 'package:ferrybeam/backend/connection_choice.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/ble_bridge.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/platform/relay_probe.dart';
import 'package:ferrybeam/src/rust/api/node.dart' show FbBleCommand;
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/state/notice_batcher.dart';
import 'package:ferrybeam/theme/theme.dart';
import 'package:ferrybeam/ui/devices/add_device.dart';
import 'package:ferrybeam/ui/devices/device_detail.dart';
import 'package:ferrybeam/ui/widgets/adaptive.dart' show FbSwitch;
import 'package:ferrybeam/ui/widgets/qr_view.dart';
import 'package:ferrybeam/ui/widgets/route_glyph.dart';
import 'package:ferrybeam/ui/shell.dart' show conversationFromTap;
import 'package:ferrybeam/ui/settings/connection_settings.dart';
import 'package:ferrybeam/ui/settings/settings_page.dart';
import 'package:ferrybeam/version.dart';
import 'package:ferrybeam/ui/timeline/conversation_list.dart';
import 'package:ferrybeam/ui/timeline/entries.dart';
import 'package:ferrybeam/ui/timeline/full_text_page.dart';
import 'package:ferrybeam/ui/timeline/home_page.dart';
import 'package:ferrybeam/ui/timeline/links.dart';
import 'package:ferrybeam/ui/timeline/timeline_page.dart';
import 'package:ferrybeam/ui/files/file_actions.dart';
import 'package:ferrybeam/ui/files/safe_image.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:cupertino_ui/cupertino_ui.dart'
    show
        CupertinoActionSheet,
        CupertinoAlertDialog,
        CupertinoContextMenuAction,
        CupertinoDialogAction;
import 'package:material_ui/material_ui.dart';

/// Everything a test needs to drive the app over the fake backend.
class Harness {
  Harness(this.backend, this.controller, this.platform);

  final FakeBackend backend;
  final AppController controller;
  final NoopPlatformServices platform;

  /// Opens a conversation the way a tap on its row does.
  Future<void> open(WidgetTester tester, Scope scope) async {
    unawaited(controller.openConversation(scope));
    await tester.pump();
    await tester.pump();
    // On a phone the conversation slides in as a page.
    await tester.pump(const Duration(milliseconds: 600));
  }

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
  bool mac = false,
  int tab = 0,
  ConnectionPrefs prefs = const ConnectionPrefs(),
  UiPrefs uiPrefs = const UiPrefs(),
  Locale? locale = const Locale('en'),
  int others = 3,
  Scope? open,
  BleBridge? ble,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);

  final backend = FakeBackend(autoSimulate: false, otherDevices: others);
  final controller = AppController(backend, ble: ble)
    ..connectionPrefs = prefs
    ..setUiPrefs(uiPrefs);
  final platform = NoopPlatformServices(
    isDesktop: desktop,
    isAndroid: !desktop && !ios,
    isIOS: ios,
    isMacOS: mac,
  );
  await tester.pumpWidget(
    FerryBeamApp(
      controller: controller,
      platform: platform,
      options: LaunchOptions(locale: locale, tab: tab),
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
  // A wide window opens "All devices" beside the list.
  await tester.pump();
  await tester.pump();
  final h = Harness(backend, controller, platform);
  if (open != null) await h.open(tester, open);
  return h;
}

/// The seeded conversations.
const _phone = Scope.withDevice(FakeBackend.phoneId);
const _laptop = Scope.withDevice(FakeBackend.laptopId);
const _nas = Scope.withDevice(FakeBackend.nasId);
const _web = Scope.withDevice(FakeBackend.webId);

/// The sheet that asks where something from outside goes has slid in, or
/// has closed and what was chosen has been sent.
Future<void> _sheetMoved(WidgetTester tester) async {
  await tester.pump();
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 300));
}

/// A choice of the sheet, announced as selected ([on]) or not.
Matcher _picked(bool on) => isSemantics(
  isInMutuallyExclusiveGroup: true,
  hasCheckedState: true,
  isChecked: on,
);

void main() {
  group('main screen', () {
    testWidgets('several devices: a list of conversations, "All devices" '
        'first', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 900),
        desktop: false,
      );

      // A header like a chat's: one line on the other devices (the phone
      // and the laptop are reachable, the home server is not).
      expect(find.text('Messages'), findsWidgets);
      expect(find.text('2 devices online'), findsOneWidget);
      // "All devices" on top, then the devices, newest message first.
      final ys = [
        for (final key in [
          'conversation-all',
          'conversation-${FakeBackend.phoneId}',
          'conversation-${FakeBackend.laptopId}',
          'conversation-${FakeBackend.nasId}',
        ])
          tester.getTopLeft(find.byKey(ValueKey(key))).dy,
      ];
      expect(ys, orderedEquals([...ys]..sort()));
      // Each row: the name and the newest message.
      expect(find.text('All Devices'), findsOneWidget);
      expect(find.text('Taking the 18:40 ferry home tonight.'), findsOneWidget);
      expect(find.textContaining('480 216'), findsOneWidget);
      expect(find.text('training-set.zip'), findsOneWidget);
      expect(find.text('Home server'), findsOneWidget);
      // On a phone nothing is open until a row is tapped.
      expect(find.byType(Composer), findsNothing);

      // A tap on the header opens the devices page.
      await tester.tap(find.byKey(const ValueKey('home-header')));
      await tester.pump();
      expect(find.text('Other devices (3)'), findsOneWidget);

      await h.close(tester);
    });

    testWidgets('phone: a row opens its conversation full screen; back '
        'returns to the list', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 900),
        desktop: false,
      );
      expect(find.byType(NavigationBar), findsOneWidget);

      await tester.tap(
        find.byKey(const ValueKey('conversation-${FakeBackend.phoneId}')),
      );
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 600));
      expect(h.controller.openScope, _phone);
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-title')))
            .data,
        'Pixel 8',
      );
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-status')))
            .data,
        'Connected',
      );
      // The conversation has the screen, like a chat app's.
      expect(find.byType(NavigationBar), findsNothing);
      // Only what went between this device and the phone.
      expect(find.textContaining('480 216'), findsOneWidget);
      expect(find.textContaining('Design review'), findsNothing);
      expect(find.text('Taking the 18:40 ferry home tonight.'), findsNothing);

      await tester.tap(find.byKey(const ValueKey('conversation-back')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 600));
      expect(h.controller.openScope, isNull);
      expect(find.byType(NavigationBar), findsOneWidget);
      expect(find.byType(Composer), findsNothing);

      // The system's back does the same.
      await h.open(tester, _laptop);
      expect(find.byType(Composer), findsOneWidget);
      await tester.binding.handlePopRoute();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 600));
      expect(h.controller.openScope, isNull);
      expect(find.byType(Composer), findsNothing);

      await h.close(tester);
    });

    testWidgets('iPhone: a swipe from the left edge closes the conversation', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 844),
          desktop: false,
        );
        await h.open(tester, _phone);
        expect(find.byType(Composer), findsOneWidget);

        // Half way across is not enough to give up on it...
        // From beside the messages, as a thumb would.
        final edge = tester.getTopLeft(find.byType(Composer)).dy - 200;
        final gesture = await tester.startGesture(Offset(4, edge));
        for (var i = 0; i < 6; i++) {
          await gesture.moveBy(const Offset(20, 0));
          await tester.pump(const Duration(milliseconds: 16));
        }
        expect(h.controller.openScope, _phone);
        // ...but carried on and let go, it goes back to the list.
        for (var i = 0; i < 9; i++) {
          await gesture.moveBy(const Offset(20, 0));
          await tester.pump(const Duration(milliseconds: 16));
        }
        await gesture.up();
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 600));
        expect(h.controller.openScope, isNull);
        expect(find.byType(Composer), findsNothing);
        expect(
          find.byKey(const ValueKey('conversation-${FakeBackend.phoneId}')),
          findsOneWidget,
        );
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('a wide window: the list on the left, the conversation on '
        'the right', (tester) async {
      final h = await pumpApp(tester);
      final title = find.byKey(const ValueKey('conversation-title'));

      // "All devices" is open beside the list to begin with.
      expect(h.controller.openScope, Scope.allDevices);
      expect(tester.widget<Text>(title).data, 'All Devices');
      expect(
        tester.getTopLeft(title).dx,
        greaterThan(
          tester.getTopRight(find.byKey(const ValueKey('conversation-all'))).dx,
        ),
      );
      expect(find.byType(NavigationRail), findsNothing);

      await tester.tap(
        find.byKey(const ValueKey('conversation-${FakeBackend.laptopId}')),
      );
      await tester.pump();
      await tester.pump();
      expect(tester.widget<Text>(title).data, 'Work laptop');
      expect(find.textContaining('Design review'), findsOneWidget);
      // The list stays.
      expect(find.byKey(const ValueKey('conversation-all')), findsOneWidget);

      await h.close(tester);
    });

    testWidgets('a wide window: the list can be dragged wider and narrower, '
        'and a double-click puts it back', (tester) async {
      final h = await pumpApp(tester);
      final list = find.byType(ConversationList);
      final handle = find.byKey(const ValueKey('list-resize-handle'));
      expect(tester.getSize(list).width, HomePage.listWidth);

      await tester.drag(handle, const Offset(60, 0));
      await tester.pump();
      expect(tester.getSize(list).width, greaterThan(HomePage.listWidth + 30));
      expect(h.controller.listWidth, tester.getSize(list).width);

      // Never narrower than the least, however far it is dragged.
      await tester.drag(handle, const Offset(-600, 0));
      await tester.pump();
      expect(tester.getSize(list).width, HomePage.minListWidth);

      await tester.tap(handle);
      await tester.pump(kDoubleTapMinTime);
      await tester.tap(handle);
      await tester.pumpAndSettle();
      expect(h.controller.listWidth, isNull);
      expect(tester.getSize(list).width, HomePage.listWidth);

      await h.close(tester);
    });

    testWidgets('what is written in a conversation goes to that device '
        'only; in "All devices" to every device', (tester) async {
      final h = await pumpApp(tester, open: _phone);
      expect(find.text('Message Pixel 8'), findsOneWidget);

      await tester.enterText(find.byType(TextField), 'hello from the test');
      await tester.pump();
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(_inChat(find.text('hello from the test')), findsOneWidget);
      final sent = h.controller.openItems.last as TextItem;
      expect(sent.text, 'hello from the test');
      expect(sent.isMine, isTrue);
      expect(sent.toAll, isFalse);
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.phoneId]);

      await h.open(tester, Scope.allDevices);
      expect(find.text('Send to all your devices'), findsOneWidget);
      await tester.enterText(find.byType(TextField), 'to everyone');
      await tester.pump();
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      final all = h.controller.openItems.last as TextItem;
      expect(all.text, 'to everyone');
      expect(all.toAll, isTrue);
      expect(all.otherRecipients.map((r) => r.device).toSet(), {
        FakeBackend.phoneId,
        FakeBackend.laptopId,
        FakeBackend.nasId,
      });

      // Each stays in its own conversation.
      await h.open(tester, _phone);
      expect(_inChat(find.text('to everyone')), findsNothing);
      expect(_inChat(find.text('hello from the test')), findsOneWidget);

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

    testWidgets('a share from another app: shown first, then sent to the '
        'device picked', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 860),
      );
      SemanticsNode row(String key) =>
          tester.getSemantics(find.byKey(ValueKey(key)));
      final before = h.controller.items.length;

      h.platform.shareController.add(
        const SharedPayload(text: 'shared but refused'),
      );
      await _sheetMoved(tester);
      expect(find.text('Send to which device?'), findsOneWidget);
      expect(find.text('shared but refused'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);
      expect(h.controller.items.length, before);

      h.platform.shareController.add(
        const SharedPayload(text: 'shared and confirmed'),
      );
      await _sheetMoved(tester);
      // Radio dots, no checkmark (that is iPhone's).
      expect(find.byKey(const ValueKey('target-dot')), findsNWidgets(4));
      expect(find.byKey(const ValueKey('target-check')), findsNothing);
      // One choice: "All devices" or one of them; "All devices" at first.
      expect(row('target-all'), _picked(true));
      expect(row('target-${FakeBackend.laptopId}'), _picked(false));
      await tester.tap(find.byKey(ValueKey('target-${FakeBackend.laptopId}')));
      await tester.pump();
      expect(row('target-all'), _picked(false));
      expect(row('target-${FakeBackend.laptopId}'), _picked(true));
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);
      final last = h.controller.items.last as TextItem;
      expect(last.text, 'shared and confirmed');
      expect(last.otherRecipients.map((r) => r.device), [FakeBackend.laptopId]);

      // The next time it starts on the one used last.
      h.platform.shareController.add(const SharedPayload(text: 'again'));
      await _sheetMoved(tester);
      expect(row('target-${FakeBackend.laptopId}'), _picked(true));
      expect(row('target-all'), _picked(false));
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);

      await h.close(tester);
    });

    testWidgets('iPhone: files shared from another app are shown first; '
        'refusing them deletes their outbox copies', (tester) async {
      // ios/Runner/SharedItems.swift moves what the share extension left
      // into Library/Caches/outbox/<n>/<name> before Dart sees it.
      final root = Directory.systemTemp.createTempSync('fb-share-');
      addTearDown(() => root.deleteSync(recursive: true));
      final sep = Platform.pathSeparator;
      final copy = File('${root.path}${sep}outbox${sep}a1${sep}IMG_0001.HEIC')
        ..createSync(recursive: true)
        ..writeAsBytesSync(List.filled(2048, 7));
      final h = await pumpApp(
        tester,
        desktop: false,
        ios: true,
        size: const Size(420, 860),
      );
      final before = h.controller.items.length;

      h.platform.shareController.add(SharedPayload(paths: [copy.path]));
      await _sheetMoved(tester);
      expect(find.text('Send to which device?'), findsOneWidget);
      expect(find.textContaining('IMG_0001.HEIC'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);
      expect(h.controller.items.length, before);
      expect(copy.parent.existsSync(), isFalse);
      expect(Directory('${root.path}/outbox').existsSync(), isTrue);

      await h.close(tester);
    });

    testWidgets('a phone: shared photos are prepared unless "Send photos as '
        'originals" is on, the remembered choice of the "+" menu', (
      tester,
    ) async {
      const picked = '/cache/outbox/7/IMG_0001.HEIC';
      const prepared = '/cache/outbox/7/IMG_0001.jpg';
      const document = '/cache/outbox/8/report.pdf';
      final row = find.byKey(const ValueKey('photos-as-originals-row'));
      final toggle = find.byKey(const ValueKey('photos-as-originals'));
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 860),
      );
      h.platform
        ..photoPreparing = true
        ..preparedPaths = {picked: prepared};
      Future<void> share(List<String> paths) async {
        h.platform.shareController.add(SharedPayload(paths: paths));
        await _sheetMoved(tester);
        expect(find.byKey(const ValueKey('target-sheet')), findsOneWidget);
      }

      Future<void> send() async {
        await tester.tap(find.byKey(const ValueKey('target-send')));
        await _sheetMoved(tester);
      }

      // The files do not exist here, so every size reads 0 B. One file shows
      // its name, then its size; several files one line with their total.
      Finder inSummary(String text) => find.descendant(
        of: find.byKey(const ValueKey('target-summary')),
        matching: find.text(text),
      );
      final photoName = inSummary('IMG_0001.HEIC');
      final asOriginal = inSummary('  ·  Original 0 B');
      final plain = inSummary('  ·  0 B');

      // Off at first: the photo is converted, the document is not touched.
      // A photo among them: the total is the originals'.
      await share([picked, document]);
      expect(find.text('Send photos as originals'), findsOneWidget);
      expect(tester.widget<FbSwitch>(toggle).value, isFalse);
      expect(inSummary('2 files · Original 0 B'), findsOneWidget);
      expect(inSummary('2 files · 0 B'), findsNothing);
      await send();
      expect(h.platform.preparedPhotos, [
        [picked, document],
      ]);
      expect(h.backend.movedPaths, [prepared, document]);

      // Turned on in the sheet: sent as shared, and remembered.
      await share([picked]);
      expect(photoName, findsOneWidget);
      expect(asOriginal, findsOneWidget);
      await tester.tap(row);
      await tester.pump();
      expect(tester.widget<FbSwitch>(toggle).value, isTrue);
      expect(h.controller.uiPrefs.photosAsOriginals, isTrue);
      expect(plain, findsOneWidget);
      expect(asOriginal, findsNothing);
      await send();
      expect(h.platform.preparedPhotos, hasLength(1));
      expect(h.backend.movedPaths, [prepared, document, picked]);

      await share([picked]);
      expect(tester.widget<FbSwitch>(toggle).value, isTrue);
      expect(photoName, findsOneWidget);
      expect(plain, findsOneWidget);
      await tester.tap(toggle);
      await tester.pump();
      expect(h.controller.uiPrefs.photosAsOriginals, isFalse);
      expect(asOriginal, findsOneWidget);
      await send();
      expect(h.platform.preparedPhotos, hasLength(2));

      // Nothing to convert: no switch.
      await share([document]);
      expect(row, findsNothing);
      expect(inSummary('report.pdf'), findsOneWidget);
      expect(plain, findsOneWidget);
      expect(find.textContaining('Original'), findsNothing);
      await send();
      expect(h.platform.preparedPhotos, hasLength(2));

      // A PNG is prepared like a photo.
      const screenshot = '/cache/outbox/9/Screenshot_20261221-101500.PNG';
      await share([screenshot]);
      expect(row, findsOneWidget);
      expect(tester.widget<FbSwitch>(toggle).value, isFalse);
      expect(inSummary('Screenshot_20261221-101500.PNG'), findsOneWidget);
      expect(asOriginal, findsOneWidget);
      await send();
      expect(h.platform.preparedPhotos, hasLength(3));
      expect(h.platform.preparedPhotos.last, [screenshot]);

      await h.close(tester);
    });

    testWidgets('dropped files with no conversation on screen: the device is '
        'picked first', (tester) async {
      // A narrow window shows only the list.
      final h = await pumpApp(tester, size: const Size(600, 900));
      expect(h.controller.openScope, isNull);

      h.platform.simulateHover!(true);
      await tester.pump();
      expect(find.text('Drop to send'), findsOneWidget);
      expect(find.text('Choose a device after dropping'), findsOneWidget);
      h.platform.simulateHover!(false);
      await tester.pump();

      h.platform.simulateDrop!([r'C:\tmp\notes.txt']);
      await _sheetMoved(tester);
      expect(find.text('Send to which device?'), findsOneWidget);
      await tester.tap(find.byKey(ValueKey('target-${FakeBackend.phoneId}')));
      await tester.pump();
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);

      final sent = h.controller.items.whereType<FileItem>().last;
      expect(sent.name, 'notes.txt');
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.phoneId]);
      expect(h.controller.lastTarget, _phone);

      await h.close(tester);
    });

    testWidgets('files dropped on a conversation wait in its send box', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      // "All devices" is open beside the list.
      h.platform.simulateHover!(true);
      await tester.pump();
      expect(find.text('Drop to add files'), findsOneWidget);
      expect(
        find.text('Then press Send to send them to all your devices'),
        findsOneWidget,
      );
      h.platform.simulateHover!(false);
      await tester.pump();

      await h.open(tester, _phone);
      h.platform.simulateHover!(true);
      await tester.pump();
      expect(find.text('Drop to add files'), findsOneWidget);
      expect(
        find.text('Then press Send to send them to Pixel 8'),
        findsOneWidget,
      );
      h.platform.simulateHover!(false);
      await tester.pump();

      final before = h.controller.items.length;
      const notes = r'C:\tmp\notes.txt';
      const photo = r'C:\tmp\photo.jpg';
      h.platform.simulateDrop!([notes, photo]);
      await tester.pump();
      // Already in the box: not added twice.
      h.platform.simulateDrop!([notes]);
      await tester.pump();
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);
      expect(find.byTooltip('Remove'), findsNWidgets(2));
      expect(h.controller.items, hasLength(before));
      // A picture shows a small picture of itself, other files their icon.
      expect(find.byKey(const ValueKey('staged-thumbnail')), findsOneWidget);
      // The cursor is in the text field, so typing adds the words to them.
      final field = tester.widget<TextField>(find.byType(TextField));
      expect(field.focusNode!.hasFocus, isTrue);

      await tester.enterText(find.byType(TextField), 'for the meeting');
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      // Referenced where they are, files first, then the words.
      expect(h.backend.movedPaths, isEmpty);
      final files = h.controller.items.whereType<FileItem>().toList();
      expect([for (final f in files) f.localPath], containsAll([notes, photo]));
      final text = h.controller.items.last as TextItem;
      expect(text.text, 'for the meeting');
      expect(text.otherRecipients.single.device, FakeBackend.phoneId);
      expect(find.byKey(const ValueKey('staged-files')), findsNothing);
      await h.close(tester);
    });

    testWidgets('a dropped folder is staged with a folder icon', (
      tester,
    ) async {
      final h = await pumpApp(tester, open: _phone);
      final dir = (await tester.runAsync(
        () => Directory.systemTemp.createTemp('fb-drop-'),
      ))!;
      addTearDown(() => dir.deleteSync(recursive: true));
      final name = dir.path.split(Platform.pathSeparator).last;
      // A folder's path may come with a separator at the end.
      h.platform.simulateDrop!(['${dir.path}${Platform.pathSeparator}']);
      await tester.pump();
      await tester.runAsync(
        () => Future<void>.delayed(const Duration(milliseconds: 100)),
      );
      await tester.pump();
      final staged = find.byKey(const ValueKey('staged-files'));
      expect(
        find.descendant(of: staged, matching: find.text(name)),
        findsOneWidget,
      );
      expect(
        find.descendant(
          of: staged,
          matching: find.byIcon(Icons.folder_outlined),
        ),
        findsOneWidget,
      );
      await h.close(tester);
    });

    group('a staged picture opens large', () {
      /// A real small picture in a new folder, so its thumbnail decodes.
      Future<String> writePicture(WidgetTester tester) async {
        final path = await tester.runAsync(() async {
          final dir = await Directory.systemTemp.createTemp('fb-staged-');
          addTearDown(() {
            try {
              dir.deleteSync(recursive: true);
            } on FileSystemException {
              // Still open on Windows; the system's temp folder is cleaned.
            }
          });
          final recorder = ui.PictureRecorder();
          Canvas(recorder).drawRect(
            const Rect.fromLTWH(0, 0, 40, 30),
            Paint()..color = const Color(0xFF3366AA),
          );
          final image = await recorder.endRecording().toImage(40, 30);
          final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
          image.dispose();
          final file = File('${dir.path}${Platform.pathSeparator}shot.png');
          await file.writeAsBytes(bytes!.buffer.asUint8List());
          return file.path;
        });
        return path!;
      }

      final view = find.byKey(const ValueKey('staged-view'));
      final viewer = find.byKey(const ValueKey('staged-viewer'));

      /// Lets the thumbnails load and decode (real I/O).
      Future<void> letThumbnailsDecode(WidgetTester tester) async {
        for (var i = 0; i < 20 && view.evaluate().isEmpty; i++) {
          await tester.runAsync(
            () => Future<void>.delayed(const Duration(milliseconds: 50)),
          );
          await tester.pump();
        }
      }

      String typed(WidgetTester tester) =>
          tester.widget<TextField>(find.byType(TextField)).controller!.text;

      testWidgets('computer: a click opens the picture; Esc or close comes '
          'back to the box as it was', (tester) async {
        debugSafeToDecode = (_) async => true;
        addTearDown(() => debugSafeToDecode = null);
        final h = await pumpApp(tester, open: _phone);
        final picture = await writePicture(tester);
        const document = r'C:\tmp\report.pdf';
        h.platform.simulateDrop!([picture, document]);
        await tester.pump();
        await letThumbnailsDecode(tester);
        await tester.enterText(find.byType(TextField), 'is this the one?');
        await tester.pump();

        // Only the picture can be opened, with a hand pointer and "View".
        expect(view, findsOneWidget);
        final staged = find.byKey(const ValueKey('staged-files'));
        expect(
          find.descendant(of: staged, matching: find.byTooltip('View')),
          findsOneWidget,
        );
        final mouse = await tester.createGesture(
          kind: PointerDeviceKind.mouse,
          pointer: 1,
        );
        await mouse.addPointer(location: Offset.zero);
        addTearDown(mouse.removePointer);
        // The whole chip takes the hover fill, not just the part pointed at.
        Color? chipColor(Finder inside) {
          final chip = find.ancestor(
            of: inside,
            matching: find.byKey(const ValueKey('staged-chip')),
          );
          final box = tester.widget<Container>(chip).decoration!;
          return (box as BoxDecoration).color;
        }

        final colors = tester.element(view).fb;
        final pdf = find.descendant(
          of: staged,
          matching: find.text('report.pdf'),
        );
        expect(chipColor(view), colors.fog);
        await mouse.moveTo(tester.getCenter(view));
        await tester.pump();
        expect(
          RendererBinding.instance.mouseTracker.debugDeviceActiveCursor(1),
          SystemMouseCursors.click,
        );
        expect(chipColor(view), colors.raised);
        // Over "Remove" only that button shows it is pointed at.
        await mouse.moveTo(
          tester.getCenter(
            find.descendant(
              of: find.ancestor(
                of: view,
                matching: find.byKey(const ValueKey('staged-chip')),
              ),
              matching: find.byTooltip('Remove'),
            ),
          ),
        );
        await tester.pump();
        expect(chipColor(view), colors.fog);
        // A chip that opens nothing does not change.
        await mouse.moveTo(tester.getCenter(pdf));
        await tester.pump();
        expect(chipColor(pdf), colors.fog);
        await mouse.moveTo(Offset.zero);
        await tester.pump();
        expect(chipColor(view), colors.fog);

        // A file that is not a picture opens nothing.
        await tester.tap(
          find.descendant(of: staged, matching: find.text('report.pdf')),
        );
        await tester.pump(const Duration(milliseconds: 300));
        expect(viewer, findsNothing);

        await tester.tap(view);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        expect(viewer, findsOneWidget);
        expect(
          find.descendant(of: viewer, matching: find.text('shot.png')),
          findsOneWidget,
        );
        // Not a message yet: nothing acts on it.
        expect(find.byKey(const ValueKey('image-viewer-more')), findsNothing);
        for (final action in ['More', 'Save as…', 'Save']) {
          expect(
            find.descendant(of: viewer, matching: find.byTooltip(action)),
            findsNothing,
          );
        }
        // One picture: no arrows to others.
        expect(
          find.descendant(of: viewer, matching: find.byType(IconButton)),
          findsOneWidget,
        );

        await tester.sendKeyEvent(LogicalKeyboardKey.escape);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        expect(viewer, findsNothing);
        expect(find.byTooltip('Remove'), findsNWidgets(2));
        expect(typed(tester), 'is this the one?');
        final field = tester.widget<TextField>(find.byType(TextField));
        expect(field.focusNode!.hasFocus, isTrue);

        // The close button too.
        await tester.tap(view);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        await tester.tap(
          find.descendant(of: viewer, matching: find.byTooltip('Close')),
        );
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        expect(viewer, findsNothing);

        // "Remove" still removes the picture.
        await tester.tap(find.byTooltip('Remove').first);
        await tester.pump();
        expect(view, findsNothing);
        expect(find.byTooltip('Remove'), findsOneWidget);
        expect(
          h.controller.items.whereType<FileItem>().map((f) => f.localPath),
          isNot(contains(picture)),
        );
        await h.close(tester);
      });

      testWidgets('phone: a tap opens the picture, no tooltip', (tester) async {
        debugSafeToDecode = (_) async => true;
        addTearDown(() => debugSafeToDecode = null);
        final h = await pumpApp(
          tester,
          desktop: false,
          size: const Size(420, 2400),
          open: _phone,
        );
        final picture = await writePicture(tester);
        h.platform.filesToPick = [picture];
        await tester.tap(find.byTooltip('Add files'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Files'));
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 400));
        await letThumbnailsDecode(tester);
        expect(view, findsOneWidget);
        expect(find.byTooltip('View'), findsNothing);

        await tester.tap(view);
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        expect(viewer, findsOneWidget);
        // The system's back closes it; the conversation stays open.
        await tester.binding.handlePopRoute();
        await tester.pump();
        await tester.pump(const Duration(milliseconds: 300));
        expect(viewer, findsNothing);
        expect(h.controller.openScope, _phone);
        expect(view, findsOneWidget);
        expect(h.platform.discarded, isEmpty);
        await h.close(tester);
      });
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

      await tester.tap(find.text('Add device'));
      await tester.pump();
      await tester.pump();
      await tester.pump();
      await tester.pump();

      // The start of the text code (the rest is hidden) and the button.
      expect(find.byKey(const ValueKey('pair-code')), findsOneWidget);
      expect(find.text('Copy pairing code'), findsOneWidget);

      await h.close(tester);
    });
  });

  group('slow line', () {
    Finder sendNow(ItemId id) => find.descendant(
      of: _fileCard(id),
      matching: find.text('Send now (slower)'),
    );
    Future<void> settle(WidgetTester tester) async {
      await tester.pump();
      await tester.pump();
      await tester.pump();
    }

    testWidgets('over the relay: up to 10 MB goes, larger waits on its card', (
      tester,
    ) async {
      final h = await pumpApp(tester, open: _laptop);
      expect(h.controller.connection!.slowFiles, SlowFiles.standard);
      final small = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'note.pdf',
        10 << 20,
      );
      final large = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        (10 << 20) + 1,
      );
      await settle(tester);

      expect(_file(h, small).state, FileState.transferring);
      expect(_file(h, small).via, PeerConnection.relay);
      expect(sendNow(small), findsNothing);
      expect(find.textContaining('The connection is slow'), findsWidgets);

      // Nothing pops up: the card says why it waits and offers the button.
      expect(_file(h, large).state, FileState.awaitingRelayConfirm);
      expect(find.byType(AlertDialog), findsNothing);
      expect(find.byType(SnackBar), findsNothing);
      expect(
        find.descendant(
          of: _fileCard(large),
          matching: find.textContaining(
            'This file is large and the connection is slow. '
            'It will take about',
          ),
        ),
        findsOneWidget,
      );
      await tester.ensureVisible(sendNow(large));
      await tester.tap(sendNow(large));
      await settle(tester);
      expect(_file(h, large).state, FileState.transferring);
      expect(_file(h, large).via, PeerConnection.relay);

      await h.close(tester);
    });

    testWidgets('a waiting file starts by itself on a faster line', (
      tester,
    ) async {
      final h = await pumpApp(tester, open: _laptop);
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        50 << 20,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.awaitingRelayConfirm);
      h.backend.simulatePeerState(FakeBackend.laptopId, PeerConnection.direct);
      await settle(tester);
      expect(_file(h, id).state, FileState.transferring);
      expect(_file(h, id).via, PeerConnection.direct);

      await h.close(tester);
    });

    testWidgets('the shared relay has a hard cap: no button, no setting '
        'lifts it', (tester) async {
      final h = await pumpApp(tester, open: _laptop);
      // The seeded 1.2 GB file from the laptop (on the official relay) is
      // over the 100 MB cap.
      final big = h.controller.items.whereType<FileItem>().firstWhere(
        (f) => f.size > 1000000000 && f.state == FileState.awaitingDirect,
      );
      await settle(tester);
      expect(sendNow(big.id), findsNothing);
      expect(
        find.descendant(
          of: _fileCard(big.id),
          matching: find.textContaining(
            'This file is too large for the current connection',
          ),
        ),
        findsOneWidget,
      );
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.unlimited(),
      );
      await settle(tester);
      expect(_file(h, big.id).state, FileState.awaitingDirect);
      expect(sendNow(big.id), findsNothing);

      // The line gets faster: it starts by itself.
      h.backend.simulatePeerState(FakeBackend.laptopId, PeerConnection.direct);
      await settle(tester);
      expect(_file(h, big.id).state, FileState.transferring);

      await h.close(tester);
    });

    testWidgets('the cap comes from a replaceable source', (tester) async {
      relayFileLimit = const _FixedLimit(10 << 20);
      addTearDown(() => relayFileLimit = const BuildRelayFileLimit());
      final h = await pumpApp(tester);
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.unlimited(),
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        50 << 20,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.awaitingDirect);

      await h.close(tester);
    });

    testWidgets('"no limit" never asks', (tester) async {
      final h = await pumpApp(tester, open: _laptop);
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.unlimited(),
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        90 << 20,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.transferring);
      expect(_file(h, id).via, PeerConnection.relay);
      expect(sendNow(id), findsNothing);

      await h.close(tester);
    });

    testWidgets('your own relay has no cap: a huge file can be sent anyway', (
      tester,
    ) async {
      final h = await pumpApp(tester, open: _laptop);
      await h.controller.updateConnection(
        server: ServerMode.custom,
        customUrl: 'https://relay.example.com',
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'movie.mkv',
        1500 << 20,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.awaitingRelayConfirm);
      await tester.ensureVisible(sendNow(id));
      await tester.tap(sendNow(id));
      await settle(tester);
      expect(_file(h, id).state, FileState.transferring);

      await h.close(tester);
    });

    testWidgets('a direct connection is never held, whatever the setting', (
      tester,
    ) async {
      final h = await pumpApp(tester);
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.never(),
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.phoneId,
        'movie.mkv',
        1500 << 20,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.transferring);
      expect(_file(h, id).via, PeerConnection.direct);

      await h.close(tester);
    });

    testWidgets('Bluetooth: the same size rule, the card and the button, '
        'and no cap', (tester) async {
      final h = await pumpApp(tester, open: _laptop);
      h.backend.simulatePeerState(
        FakeBackend.laptopId,
        PeerConnection.bluetooth,
      );
      final small = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'note.pdf',
        5 << 20,
      );
      // Larger than the shared relay's cap, which is not Bluetooth's.
      final large = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'movie.mkv',
        150 << 20,
      );
      await settle(tester);

      expect(_file(h, small).state, FileState.transferring);
      expect(_file(h, small).via, PeerConnection.bluetooth);
      expect(find.textContaining('The connection is slow'), findsWidgets);
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-status')))
            .data,
        'Connected, slower',
      );

      expect(_file(h, large).state, FileState.awaitingRelayConfirm);
      expect(_file(h, large).via, PeerConnection.bluetooth);
      expect(
        find.descendant(
          of: _fileCard(large),
          matching: find.textContaining(
            'This file is large and the connection is slow',
          ),
        ),
        findsOneWidget,
      );
      await tester.ensureVisible(sendNow(large));
      await tester.tap(sendNow(large));
      await settle(tester);
      expect(_file(h, large).state, FileState.transferring);
      expect(_file(h, large).via, PeerConnection.bluetooth);

      await h.close(tester);
    });

    testWidgets('one yes per file holds when the line changes', (tester) async {
      final h = await pumpApp(tester, open: _laptop);
      h.backend.simulatePeerState(
        FakeBackend.laptopId,
        PeerConnection.bluetooth,
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        50 << 20,
      );
      await settle(tester);
      expect(_file(h, id).via, PeerConnection.bluetooth);
      // The connection moves to the relay just before the answer arrives:
      // the yes still holds (asked once per file).
      h.backend.simulatePeerState(FakeBackend.laptopId, PeerConnection.relay);
      await h.controller.confirmRelay(id, allow: true);
      await settle(tester);
      expect(_file(h, id).state, isNot(FileState.awaitingRelayConfirm));

      await h.close(tester);
    });

    testWidgets('from a web browser: no promise of a faster connection', (
      tester,
    ) async {
      final h = await pumpApp(tester, others: 4, open: _web);
      Finder onCard(ItemId id, String text) => find.descendant(
        of: _fileCard(id),
        matching: find.textContaining(text),
      );

      // Moving: slower because of the browser, no Wi-Fi advice.
      final small = h.backend.simulateIncomingFile(
        FakeBackend.webId,
        'note.pdf',
        5 << 20,
      );
      // Above the "ask" size: the question says it starts only on a yes.
      final large = h.backend.simulateIncomingFile(
        FakeBackend.webId,
        'scan.pdf',
        50 << 20,
      );
      // Above the shared relay's cap: it can't go at all.
      final huge = h.backend.simulateIncomingFile(
        FakeBackend.webId,
        'movie.mkv',
        150 << 20,
      );
      await settle(tester);
      expect(_file(h, small).state, FileState.transferring);
      expect(
        onCard(small, 'The other device is a web browser, so this is slower'),
        findsOneWidget,
      );
      expect(find.textContaining('same Wi-Fi'), findsNothing);

      expect(_file(h, large).state, FileState.awaitingRelayConfirm);
      expect(
        onCard(large, 'It is sent only if you select “Send now (slower)”'),
        findsOneWidget,
      );
      expect(onCard(large, 'starts automatically'), findsNothing);

      expect(_file(h, huge).state, FileState.awaitingDirect);
      expect(
        onCard(huge, 'too large to send to or from the web version'),
        findsOneWidget,
      );
      expect(sendNow(huge), findsNothing);

      // Told to wait once: nothing faster will come, so the button stays.
      await h.controller.confirmRelay(large, allow: false);
      await settle(tester);
      expect(_file(h, large).state, FileState.awaitingDirect);
      expect(onCard(large, 'which is always slower'), findsOneWidget);
      await tester.ensureVisible(sendNow(large));
      await tester.tap(sendNow(large));
      await settle(tester);
      expect(_file(h, large).state, FileState.transferring);

      await h.close(tester);
    });

    testWidgets('from a web browser with "direct connection only": the card '
        'says it can\'t be received', (tester) async {
      final h = await pumpApp(tester, others: 4, open: _web);
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.never(),
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.webId,
        'note.txt',
        1 << 20,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.awaitingDirect);
      expect(sendNow(id), findsNothing);
      expect(
        find.descendant(
          of: _fileCard(id),
          matching: find.textContaining('This file can’t be received'),
        ),
        findsOneWidget,
      );
      expect(
        find.textContaining('Waiting for a direct connection'),
        findsNothing,
      );

      await h.close(tester);
    });

    testWidgets('from a web browser to all devices: another device may serve '
        'it, so the usual words', (tester) async {
      final h = await pumpApp(tester, others: 4, open: Scope.allDevices);
      final id = h.backend.simulateIncomingFile(
        FakeBackend.webId,
        'note.pdf',
        5 << 20,
        toAll: true,
      );
      await settle(tester);
      expect(_file(h, id).state, FileState.transferring);
      expect(
        find.descendant(
          of: _fileCard(id),
          matching: find.textContaining('The connection is slow'),
        ),
        findsOneWidget,
      );

      await h.close(tester);
    });

    testWidgets('"never" holds every file on the relay and on Bluetooth, '
        'without a button', (tester) async {
      final h = await pumpApp(tester, open: _laptop);
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.never(),
      );
      for (final line in [PeerConnection.relay, PeerConnection.bluetooth]) {
        h.backend.simulatePeerState(FakeBackend.laptopId, line);
        final id = h.backend.simulateIncomingFile(
          FakeBackend.laptopId,
          'note-${line.name}.txt',
          1 << 20,
        );
        await settle(tester);
        expect(_file(h, id).state, FileState.awaitingDirect, reason: '$line');
        expect(sendNow(id), findsNothing);
        expect(
          find.descendant(
            of: _fileCard(id),
            matching: find.textContaining('With the current setting'),
          ),
          findsOneWidget,
        );
      }

      await h.close(tester);
    });
  });

  group('settings', () {
    /// [finder] on the settings page (not the side rail or another tab).
    Finder onPage(Finder finder) =>
        find.descendant(of: find.byType(SettingsPage), matching: finder);

    testWidgets('everyday settings in groups, in order; nothing technical', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 3200));

      final labels = [
        'This device',
        'Files',
        'Storage',
        'Messages',
        'Appearance',
        'Advanced settings',
        'About',
      ];
      final tops = [
        for (final label in labels)
          tester.getTopLeft(onPage(find.text(label))).dy,
      ];
      expect([...tops]..sort(), tops, reason: 'the groups in this order');

      // This device: its name (a tap renames it) and starting with the
      // computer.
      final name = find.byKey(const ValueKey('device-name-row'));
      expect(
        find.descendant(of: name, matching: find.text('Test PC')),
        findsOneWidget,
      );
      expect(onPage(find.text('Start with Windows')), findsOneWidget);
      expect(onPage(find.text('This computer')), findsNothing);
      // Files: the two rules, the slow one at its default.
      expect(onPage(find.text('Download automatically')), findsOneWidget);
      expect(onPage(find.text('When the connection is slow')), findsOneWidget);
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('slow-files-menu')),
          matching: find.text('Ask above 10 MB'),
        ),
        findsOneWidget,
      );
      // The largest file the official service carries, in plain words.
      expect(
        onPage(find.textContaining('Files larger than 100 MB always wait')),
        findsOneWidget,
      );
      // Messages: all three on a computer.
      expect(onPage(find.text('Press Enter to send')), findsOneWidget);
      expect(onPage(find.text('Notify about new messages')), findsOneWidget);
      expect(
        onPage(find.text('Show content in notifications')),
        findsOneWidget,
      );
      // Appearance: both follow the system.
      expect(onPage(find.text('Follow system')), findsNWidgets(2));
      // About: the version of this build.
      expect(onPage(find.text('Version $appVersion')), findsOneWidget);
      expect(appVersion, isNot('0.1.0'));

      // Nothing can be set that stops things from arriving, and no
      // technical words.
      expect(find.byKey(const ValueKey('advanced-custom')), findsNothing);
      expect(onPage(find.text('Connection server')), findsNothing);
      for (final word in [
        'relay',
        'Relay',
        'direct',
        'Direct',
        'Bluetooth',
        'offline',
        'Offline',
        'ticket',
      ]) {
        expect(onPage(find.textContaining(word)), findsNothing, reason: word);
      }

      // The advanced settings: the servers, no file rule.
      await _openAdvanced(tester);
      expect(find.byType(AdvancedSettingsPage), findsOneWidget);
      ChoiceRow row(String key) => tester.widget(find.byKey(ValueKey(key)));
      expect(h.controller.connection!.server, ServerMode.official);
      expect(row('server-official').selected, isTrue);
      expect(row('server-irohPublic').selected, isFalse);
      expect(find.text('FerryBeam relay'), findsOneWidget);
      expect(find.text('iroh public relays'), findsOneWidget);
      expect(find.text('Your own relay'), findsOneWidget);
      expect(find.text('None, local network only'), findsOneWidget);
      // Option names only, no relay host names.
      expect(find.textContaining('iroh.link'), findsNothing);
      expect(find.text('Mailbox and push server'), findsOneWidget);
      expect(find.byKey(const ValueKey('mailbox-server')), findsOneWidget);
      expect(find.text('When the connection is slow'), findsNothing);
      expect(find.byKey(const ValueKey('advanced-reset')), findsNothing);
      // The connection server first, then the mailbox server, then the
      // diagnostics.
      final server = tester.getTopLeft(find.text('Connection server')).dy;
      final mailbox = tester
          .getTopLeft(find.text('Mailbox and push server'))
          .dy;
      final diagnostics = tester
          .getTopLeft(find.byKey(const ValueKey('open-diagnostics')))
          .dy;
      expect(server < mailbox && mailbox < diagnostics, isTrue);

      await h.close(tester);
    });

    testWidgets('iPhone: no "Messages" group, the rest the same', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 2400),
          desktop: false,
          ios: true,
          tab: 2,
        );
        expect(onPage(find.text('Messages')), findsNothing);
        expect(onPage(find.text('Press Enter to send')), findsNothing);
        expect(
          onPage(find.text('Show content in notifications')),
          findsNothing,
        );
        expect(onPage(find.text('Start with Windows')), findsNothing);
        expect(onPage(find.text('Appearance')), findsOneWidget);
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('Android: only "Show content in notifications" under '
        '"Messages"', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 2400),
        desktop: false,
        tab: 2,
      );
      expect(onPage(find.text('Messages')), findsOneWidget);
      expect(
        onPage(find.text('Show content in notifications')),
        findsOneWidget,
      );
      expect(onPage(find.text('Press Enter to send')), findsNothing);
      expect(onPage(find.text('Notify about new messages')), findsNothing);
      await h.close(tester);
    });

    for (final width in [360, 1064]) {
      testWidgets('Japanese slow connection hint fits two lines at $width', (
        tester,
      ) async {
        final h = await pumpApp(
          tester,
          size: Size(width.toDouble(), 900),
          desktop: width == 1064,
          locale: const Locale('ja'),
          tab: 2,
        );
        final hint = find.descendant(
          of: find.byKey(const ValueKey('slow-files-row')),
          matching: find.textContaining('今すぐ受信'),
        );
        expect(tester.widget<Text>(hint).data, contains('100 MB'));
        final paragraph = tester.renderObject<RenderParagraph>(hint);
        final painter = TextPainter(
          text: paragraph.text,
          textDirection: paragraph.textDirection,
          textScaler: paragraph.textScaler,
        )..layout(maxWidth: paragraph.constraints.maxWidth);
        final lines = painter.computeLineMetrics();
        painter.dispose();
        expect(lines, hasLength(2));
        await h.close(tester);
      });
    }

    testWidgets('the device name row renames this device', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await tester.tap(find.byKey(const ValueKey('device-name-row')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const ValueKey('rename-field')),
        'Studio PC',
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Save'));
      await tester.pumpAndSettle();
      expect(h.controller.self!.name, 'Studio PC');
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('device-name-row')),
          matching: find.text('Studio PC'),
        ),
        findsOneWidget,
      );
      await h.close(tester);
    });

    testWidgets('when the connection is slow: every size, "don\'t ask" and '
        '"always wait" from one menu, saved in the settings', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final menu = find.byKey(const ValueKey('slow-files-menu'));
      Future<void> choose(String key) => _pick(tester, 'slow-files', key);

      await tester.ensureVisible(menu);
      await tester.tap(menu);
      await tester.pumpAndSettle();
      for (final mb in [1, 5, 10, 25, 50, 100]) {
        expect(find.text('Ask above $mb MB'), findsWidgets, reason: '$mb MB');
      }
      expect(find.text('Don’t ask'), findsOneWidget);
      expect(find.text('Always wait'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('slow-files-ask-52428800')));
      await tester.pumpAndSettle();
      expect(
        (await h.backend.settings()).slowFiles,
        const SlowFiles.askAbove(50 << 20),
      );
      expect(
        find.descendant(of: menu, matching: find.text('Ask above 50 MB')),
        findsOneWidget,
      );
      expect(onPage(find.textContaining('Smaller files')), findsOneWidget);

      await choose('never');
      expect((await h.backend.settings()).slowFiles, const SlowFiles.never());
      expect(
        onPage(find.textContaining('Files wait for a faster connection')),
        findsOneWidget,
      );
      // Nothing goes then anyway: no word about the largest file.
      expect(onPage(find.textContaining('Files larger than')), findsNothing);
      // The rule is an everyday setting: the advanced row stays plain.
      expect(find.byKey(const ValueKey('advanced-custom')), findsNothing);
      // Remembered for when the user comes back from "always wait".
      expect(h.controller.connection!.askAbove, SlowFiles.askAbove(50 << 20));

      await choose('unlimited');
      expect(
        (await h.backend.settings()).slowFiles,
        const SlowFiles.unlimited(),
      );
      expect(
        onPage(find.textContaining('Files of any size are sent right away')),
        findsOneWidget,
      );
      await h.close(tester);
    });

    testWidgets('a file waiting because of the rule links to the settings '
        'page', (tester) async {
      final h = await pumpApp(tester, open: _laptop);
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'scan.pdf',
        50 << 20,
      );
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(_file(h, id).state, FileState.awaitingRelayConfirm);
      final change = find.descendant(
        of: _fileCard(id),
        matching: find.text('Change setting'),
      );
      await tester.ensureVisible(change);
      await tester.tap(change);
      await tester.pumpAndSettle();
      expect(find.byType(AdvancedSettingsPage), findsNothing);
      expect(find.byKey(const ValueKey('slow-files-row')), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('advanced: "Reset this device" is last, asks first, then '
        'leaves the other devices and closes the page', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      // Not on the main settings page.
      expect(find.byKey(const ValueKey('reset-device')), findsNothing);
      await _openAdvanced(tester);
      final reset = find.byKey(const ValueKey('reset-device'));
      expect(reset, findsOneWidget);

      // Cancel keeps everything.
      await tester.ensureVisible(reset);
      await tester.tap(reset);
      await tester.pumpAndSettle();
      expect(find.text('Reset this device?'), findsOneWidget);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(h.backend.leaves, 0);
      expect(reset, findsOneWidget);

      // Confirmed: back to the settings page, and this device left.
      await tester.tap(reset);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('reset-device-go')));
      await tester.pumpAndSettle();
      expect(h.backend.leaves, 1);
      expect(reset, findsNothing);
      expect(find.byKey(const ValueKey('open-advanced')), findsOneWidget);
      expect(h.controller.others, isEmpty);
      await h.close(tester);
    });

    testWidgets('advanced: "Custom" for the server or the mailbox server; '
        'one "Restore defaults" for both', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      // The file rule does not count.
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.never(),
      );
      await tester.pump();
      expect(find.byKey(const ValueKey('advanced-custom')), findsNothing);

      await _openAdvanced(tester);
      final reset = find.byKey(const ValueKey('advanced-reset'));
      expect(reset, findsNothing);

      // A mailbox server of one's own.
      final change = find.descendant(
        of: find.byKey(const ValueKey('mailbox-server')),
        matching: find.text('Change'),
      );
      await tester.ensureVisible(change);
      await tester.tap(change);
      await tester.pumpAndSettle();
      await tester.enterText(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.byType(TextField),
        ),
        'https://mail.example.com',
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Save'));
      await tester.pumpAndSettle();
      expect(
        (await h.backend.settings()).serverUrl,
        'https://mail.example.com',
      );
      expect(reset, findsOneWidget);
      expect(find.text('Restore defaults'), findsOneWidget);
      await tester.pageBack();
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('advanced-custom')), findsOneWidget);

      // And another connection server.
      await _openAdvanced(tester);
      final iroh = find.byKey(const ValueKey('server-irohPublic'));
      await tester.ensureVisible(iroh);
      await tester.tap(iroh);
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      expect(h.controller.connection!.server, ServerMode.irohPublic);

      // One reset brings both back; the file rule stays as chosen.
      await tester.ensureVisible(reset);
      await tester.tap(reset);
      await tester.pump();
      // Transfers are running in the fake: asked first.
      expect(find.text('Switch relay now?'), findsOneWidget);
      await _confirmSwitchIfAsked(tester);
      final settings = await h.backend.settings();
      expect(settings.serverUrl, isNull);
      expect(settings.relayMode, RelayMode.official);
      expect(settings.relayPolicy, RelayPolicy.standard);
      expect(settings.slowFiles, const SlowFiles.never());
      expect(h.controller.advancedIsDefault, isTrue);
      expect(reset, findsNothing);
      await tester.pageBack();
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('advanced-custom')), findsNothing);

      await h.close(tester);
    });

    testWidgets('a new server alone shows "Custom"', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await h.controller.updateConnection(server: ServerMode.lanOnly);
      await tester.pump();
      expect(find.byKey(const ValueKey('advanced-custom')), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('local network only keeps the file rule, and it can be '
        'changed on the settings page (it applies to Bluetooth)', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await h.controller.updateConnection(
        server: ServerMode.official,
        slowFiles: const SlowFiles.askAbove(25 << 20),
      );
      await _openAdvanced(tester);

      final lan = find.text('None, local network only');
      await tester.ensureVisible(lan);
      await tester.tap(lan);
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      var settings = await h.backend.settings();
      expect(settings.relayPolicy, RelayPolicy.offline);
      expect(settings.slowFiles, const SlowFiles.askAbove(25 << 20));
      await tester.pageBack();
      await tester.pumpAndSettle();

      // No server in use, so no largest file to mention.
      expect(onPage(find.textContaining('Files larger than')), findsNothing);
      final menu = find.byKey(const ValueKey('slow-files-menu'));
      expect(
        find.descendant(of: menu, matching: find.text('Ask above 25 MB')),
        findsOneWidget,
      );
      await _pick(tester, 'slow-files', 'never');
      settings = await h.backend.settings();
      expect(settings.relayPolicy, RelayPolicy.offline);
      expect(settings.slowFiles, const SlowFiles.never());

      // Back online: the rule is still the one chosen.
      await _openAdvanced(tester);
      final official = find.byKey(const ValueKey('server-official'));
      await tester.ensureVisible(official);
      await tester.tap(official);
      await tester.pump();
      await _confirmSwitchIfAsked(tester);
      settings = await h.backend.settings();
      expect(settings.relayPolicy, RelayPolicy.standard);
      expect(settings.slowFiles, const SlowFiles.never());
      expect(h.controller.connection!.server, ServerMode.official);

      await h.close(tester);
    });

    testWidgets('theme and language apply at once and are kept', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        tab: 2,
        size: const Size(1200, 2600),
        locale: null,
      );
      MaterialApp app() => tester.widget(find.byType(MaterialApp));
      expect(app().themeMode, ThemeMode.system);
      expect(app().locale, isNull);

      await _pick(tester, 'theme', 'dark');
      expect(app().themeMode, ThemeMode.dark);
      expect(h.controller.uiPrefs.theme, ThemeChoice.dark);
      expect(
        Theme.of(tester.element(find.byType(SettingsPage))).brightness,
        Brightness.dark,
      );

      // The fallback fonts a label is drawn with follow the language too.
      List<String>? fallbackOf(String label) => tester
          .widget<RichText>(
            find.descendant(
              of: onPage(find.text(label)),
              matching: find.byType(RichText),
            ),
          )
          .text
          .style
          ?.fontFamilyFallback;

      await _pick(tester, 'language', 'zh');
      expect(app().locale, const Locale('zh'));
      expect(h.controller.uiPrefs.language, LanguageChoice.zh);
      expect(onPage(find.text('外观')), findsOneWidget);
      expect(onPage(find.text('深色')), findsOneWidget);
      expect(fallbackOf('外观'), FbType.fallbackFor('zh'));

      await _pick(tester, 'language', 'ja');
      expect(app().locale, const Locale('ja'));
      expect(h.controller.uiPrefs.language, LanguageChoice.ja);
      expect(onPage(find.text('外観')), findsOneWidget);
      expect(onPage(find.text('ダーク')), findsOneWidget);
      expect(fallbackOf('外観'), FbType.fallbackFor('ja'));

      await _pick(tester, 'language', 'zhHant');
      expect(
        app().locale,
        const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant'),
      );
      expect(h.controller.uiPrefs.language, LanguageChoice.zhHant);
      expect(onPage(find.text('外觀')), findsOneWidget);
      expect(onPage(find.text('深色')), findsOneWidget);
      expect(fallbackOf('外觀'), FbType.fallbackFor('zh-hant'));

      await _pick(tester, 'language', 'system');
      expect(app().locale, isNull);
      expect(onPage(find.text('Appearance')), findsOneWidget);
      expect(fallbackOf('Appearance'), FbType.fallbackFor('en'));
      await h.close(tester);
    });

    testWidgets('the language menu lists both Chinese scripts, in order', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final menu = find.byKey(const ValueKey('language-menu'));
      await tester.ensureVisible(menu);
      await tester.tap(menu);
      await tester.pumpAndSettle();
      final keys = ['system', 'zh', 'zhHant', 'en', 'ja'];
      final tops = [
        for (final key in keys)
          tester.getTopLeft(find.byKey(ValueKey('language-$key')).last).dy,
      ];
      expect(tops, [...tops]..sort());
      expect(find.text('简体中文'), findsOneWidget);
      expect(find.text('繁體中文'), findsOneWidget);
      await tester.tapAt(Offset.zero);
      await tester.pumpAndSettle();
      await h.close(tester);
    });

    testWidgets('following the system, Chinese of Taiwan is shown in '
        'Traditional Chinese', (tester) async {
      // As Windows and Linux report it: no script.
      tester.platformDispatcher.localesTestValue = const [
        Locale('zh', 'TW'),
        Locale('en'),
      ];
      addTearDown(tester.platformDispatcher.clearLocalesTestValue);
      final h = await pumpApp(
        tester,
        tab: 2,
        size: const Size(1200, 2600),
        locale: null,
      );
      final page = tester.element(find.byType(SettingsPage));
      expect(
        Localizations.localeOf(page),
        const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant'),
      );
      // Flutter's own texts (menus, tooltips) are Traditional too.
      expect(MaterialLocalizations.of(page).copyButtonLabel, '複製');
      expect(
        find.descendant(
          of: find.byType(SettingsPage),
          matching: find.text('外觀'),
        ),
        findsOneWidget,
      );
      expect(FbType.fallback, FbType.fallbackFor('zh-hant'));

      // The system switches to Simplified Chinese: so does the app.
      tester.platformDispatcher.localesTestValue = const [Locale('zh', 'CN')];
      await tester.pumpAndSettle();
      expect(
        find.descendant(
          of: find.byType(SettingsPage),
          matching: find.text('外观'),
        ),
        findsOneWidget,
      );
      expect(FbType.fallback, FbType.fallbackFor('zh'));
      await h.close(tester);
    });

    testWidgets('the test launch options win over the chosen theme and '
        'language', (tester) async {
      final backend = FakeBackend(autoSimulate: false);
      final controller = AppController(backend)
        ..setUiPrefs(
          const UiPrefs(theme: ThemeChoice.dark, language: LanguageChoice.zh),
        );
      await tester.pumpWidget(
        FerryBeamApp(
          controller: controller,
          platform: NoopPlatformServices(isDesktop: true),
          options: const LaunchOptions(
            locale: Locale('en'),
            themeMode: ThemeMode.light,
          ),
        ),
      );
      final app = tester.widget<MaterialApp>(find.byType(MaterialApp));
      expect(app.themeMode, ThemeMode.light);
      expect(app.locale, const Locale('en'));

      // Without them, the choice from the first frame on.
      await tester.pumpWidget(const SizedBox());
      await tester.pumpWidget(
        FerryBeamApp(
          controller: controller,
          platform: NoopPlatformServices(isDesktop: true),
        ),
      );
      final chosen = tester.widget<MaterialApp>(find.byType(MaterialApp));
      expect(chosen.themeMode, ThemeMode.dark);
      expect(chosen.locale, const Locale('zh'));
      await tester.pumpWidget(const SizedBox());
      controller.dispose();
      await backend.shutdown();
    });

    testWidgets('a custom relay address is checked, tested, then applied', (
      tester,
    ) async {
      relayProber = (uri) async =>
          const RelayProbeOk(Duration(milliseconds: 42));
      addTearDown(() => relayProber = probeRelay);
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await _openAdvanced(tester);

      await tester.ensureVisible(find.text('Your own relay'));
      await tester.tap(find.text('Your own relay'));
      await tester.pump();
      final field = find.byKey(const ValueKey('relay-custom-field'));
      expect(field, findsOneWidget);

      await tester.enterText(field, 'http://relay.example.com');
      await tester.ensureVisible(find.text('Use this address'));
      await tester.tap(find.text('Use this address'));
      await tester.pump();
      expect(find.textContaining('must start with https://'), findsOneWidget);
      expect((await h.backend.settings()).relayUrl, isNull);

      await tester.enterText(field, 'https://relay.example.com');
      await tester.tap(find.text('Test connection'));
      await tester.pump();
      await tester.pump();
      expect(find.text('Connected. Responded in 42 ms.'), findsOneWidget);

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
    testWidgets('a device reached over Bluetooth says so', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      h.backend.simulatePeerState(
        FakeBackend.laptopId,
        PeerConnection.bluetooth,
      );
      await tester.pump();
      await _openAdvanced(tester);
      final entry = find.byKey(const ValueKey('open-diagnostics'));
      await tester.ensureVisible(entry);
      await tester.tap(entry);
      await tester.pumpAndSettle();
      await tester.pump();

      expect(find.text('Bluetooth  120 ms'), findsOneWidget);
      expect(find.text('Relay  46 ms'), findsNothing);
      await h.close(tester);
    });

    testWidgets('advanced settings open it: relay, paths, log, copy', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      await _openAdvanced(tester);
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
      await _openAdvanced(tester);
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
      await tapFile(tester, h, 'review-deck-v3.pdf');
      expect(h.platform.previewed, [byName(h, 'review-deck-v3.pdf').localPath]);
      expect(find.byKey(const ValueKey('no-app-dialog')), findsNothing);
      await h.close(tester);
    });

    testWidgets('tapping a file sent from this computer opens the user\'s '
        'own file in the system viewer', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
      final sent = byName(h, 'quarterly-report.xlsx');
      expect(sent.state, FileState.local);
      await tapFile(tester, h, sent.name);
      expect(h.platform.previewed, [sent.localPath]);
      expect(h.platform.lastPreviewed!.own, isTrue);
      await h.close(tester);
    });

    testWidgets('no app for the file: offers another app', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
        open: _laptop,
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

    testWidgets('a picture opens in the viewer; arrows move between the '
        'pictures of its conversation', (tester) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      // A picture in another conversation is not among them.
      await _singlePicture(tester, h);
      await h.open(tester, _phone);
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
        open: _phone,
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
        open: _phone,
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
      final id = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'setup.exe',
        5 * 1024 * 1024,
      );
      await tester.pump();
      await tester.pump();
      await tester.ensureVisible(_inChat(find.text('setup.exe')));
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
        final h = await pumpApp(
          tester,
          size: const Size(1200, 2400),
          open: _laptop,
        );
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
        await tester.ensureVisible(_inChat(find.text('tool.newtype')));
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
      final id = h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'later.pdf',
        999 * 1024 * 1024 * 3,
      );
      await tester.pump();
      await tester.pump();
      await tester.ensureVisible(_inChat(find.text('later.pdf')));
      await tester.pump();
      await tester.tap(find.byKey(ValueKey('file-${id.author}-${id.seq}')));
      await tester.pump();
      expect(h.platform.previewed, isEmpty);
      await h.close(tester);
    });
    testWidgets('a phone stages picked files, then hands them to the core to '
        'keep', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
        open: _phone,
      );
      const picked = '/cache/outbox/7/photo.jpg';
      h.platform.filesToPick = [picked];
      await tester.tap(find.byTooltip('Add files'));
      await tester.pumpAndSettle();
      // A phone asks Photos or Files first.
      expect(find.text('Photos'), findsOneWidget);
      await tester.tap(find.text('Files'));
      await tester.pumpAndSettle();
      // In the box, not sent yet.
      final staged = find.byKey(const ValueKey('staged-files'));
      expect(
        find.descendant(of: staged, matching: find.text('photo.jpg')),
        findsOneWidget,
      );
      expect(h.backend.movedPaths, isEmpty);

      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(h.backend.movedPaths, [picked]);
      expect(h.platform.discarded, isEmpty);
      expect(staged, findsNothing);
      // Picked in the conversation with the phone: for the phone only.
      final sent = h.controller.items.whereType<FileItem>().last;
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.phoneId]);
      expect(sent.toAll, isFalse);
      await h.close(tester);
    });

    testWidgets('a phone\'s picked copy taken out of the box, or left in it, '
        'is deleted', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
        open: _phone,
      );
      const first = '/cache/outbox/7/report.pdf';
      const second = '/cache/outbox/8/notes.pdf';
      Future<void> pick(String path) async {
        h.platform.filesToPick = [path];
        await tester.tap(find.byTooltip('Add files'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Files'));
        await tester.pumpAndSettle();
      }

      await pick(first);
      await tester.tap(find.byTooltip('Remove'));
      await tester.pump();
      expect(find.byTooltip('Remove'), findsNothing);
      expect(h.platform.discarded, [
        [first],
      ]);

      // Back to the list: what is still in the box goes too.
      await pick(second);
      await tester.tap(find.byKey(const ValueKey('conversation-back')));
      await tester.pumpAndSettle();
      expect(h.platform.discarded, [
        [first],
        [second],
      ]);
      expect(h.backend.movedPaths, isEmpty);
      await h.close(tester);
    });

    group('a phone\'s "+" menu, photo preparing', () {
      const picked = '/cache/outbox/1/IMG_0001.HEIC';
      const prepared = '/cache/outbox/1/IMG_0001.jpg';
      final row = find.byKey(const ValueKey('photos-as-originals-row'));
      final toggle = find.byKey(const ValueKey('photos-as-originals'));

      Future<Harness> pumpPhone(
        WidgetTester tester, {
        bool canPrepare = true,
        bool ios = false,
      }) async {
        final h = await pumpApp(
          tester,
          desktop: false,
          ios: ios,
          size: const Size(420, 2400),
          open: _phone,
        );
        expect(h.platform.isAndroid, !ios);
        h.platform
          ..photoPreparing = canPrepare
          ..filesToPick = [picked]
          ..preparedPaths = {picked: prepared};
        return h;
      }

      Future<void> openSheet(WidgetTester tester) async {
        await tester.tap(find.byTooltip('Add files'));
        await tester.pumpAndSettle();
      }

      /// "Photos" or "Files" in the sheet, then Send: what was picked (and
      /// prepared) waits in the box until then.
      Future<void> pickAndSend(WidgetTester tester, String choice) async {
        await tester.tap(find.text(choice));
        await tester.pumpAndSettle();
        await tester.tap(find.byTooltip('Send'));
        await tester.pump();
        await tester.pump();
      }

      bool switchOn(WidgetTester tester) =>
          tester.widget<FbSwitch>(toggle).value;

      testWidgets('the switch is offered only where photos can be prepared', (
        tester,
      ) async {
        final h = await pumpPhone(tester, canPrepare: false);
        await openSheet(tester);
        expect(find.text('Photos'), findsOneWidget);
        expect(row, findsNothing);
        await tester.tapAt(const Offset(10, 10));
        await tester.pumpAndSettle();

        h.platform.photoPreparing = true;
        await openSheet(tester);
        expect(row, findsOneWidget);
        expect(find.text('Send photos as originals'), findsOneWidget);
        expect(find.text('Not converted, not resized'), findsOneWidget);
        expect(switchOn(tester), isFalse);
        await h.close(tester);
      });

      testWidgets('photos are prepared by default and the prepared files '
          'are sent', (tester) async {
        final h = await pumpPhone(tester);
        await openSheet(tester);
        await pickAndSend(tester, 'Photos');
        expect(h.platform.preparedPhotos, [
          [picked],
        ]);
        expect(h.backend.movedPaths, [prepared]);
        await h.close(tester);
      });

      testWidgets('"Send photos as originals" sends what was picked', (
        tester,
      ) async {
        final h = await pumpPhone(tester);
        await openSheet(tester);
        await tester.tap(toggle);
        await tester.pumpAndSettle();
        // The sheet stays open with the switch on.
        expect(find.text('Photos'), findsOneWidget);
        expect(switchOn(tester), isTrue);
        await pickAndSend(tester, 'Photos');
        expect(h.platform.preparedPhotos, isEmpty);
        expect(h.backend.movedPaths, [picked]);
        await h.close(tester);
      });

      testWidgets('the switch is remembered until it is turned off again', (
        tester,
      ) async {
        final h = await pumpPhone(tester);
        await openSheet(tester);
        await tester.tap(row);
        await tester.pumpAndSettle();
        expect(switchOn(tester), isTrue);
        expect(h.controller.uiPrefs.photosAsOriginals, isTrue);
        await tester.tapAt(const Offset(10, 10));
        await tester.pumpAndSettle();
        expect(row, findsNothing);

        // Still on when the menu opens again: photos go as picked.
        await openSheet(tester);
        expect(switchOn(tester), isTrue);
        await pickAndSend(tester, 'Photos');
        expect(h.platform.preparedPhotos, isEmpty);
        expect(h.backend.movedPaths, [picked]);

        // Turned off, photos are prepared again.
        await openSheet(tester);
        await tester.tap(toggle);
        await tester.pumpAndSettle();
        expect(h.controller.uiPrefs.photosAsOriginals, isFalse);
        await pickAndSend(tester, 'Photos');
        expect(h.platform.preparedPhotos, [
          [picked],
        ]);
        expect(h.backend.movedPaths, [picked, prepared]);
        await h.close(tester);
      });

      testWidgets('an iPhone has the same menu: prepared by default, originals '
          'with the switch on', (tester) async {
        final h = await pumpPhone(tester, ios: true);
        await openSheet(tester);
        expect(find.text('Files'), findsOneWidget);
        expect(switchOn(tester), isFalse);
        await pickAndSend(tester, 'Photos');
        expect(h.platform.preparedPhotos, [
          [picked],
        ]);
        expect(h.backend.movedPaths, [prepared]);

        await openSheet(tester);
        await tester.tap(row);
        await tester.pumpAndSettle();
        expect(switchOn(tester), isTrue);
        await pickAndSend(tester, 'Photos');
        expect(h.platform.preparedPhotos, hasLength(1));
        expect(h.backend.movedPaths, [prepared, picked]);
        await h.close(tester);
      });

      testWidgets('"Files" is never prepared', (tester) async {
        final h = await pumpPhone(tester);
        await openSheet(tester);
        await pickAndSend(tester, 'Files');
        expect(h.platform.preparedPhotos, isEmpty);
        expect(h.backend.movedPaths, [picked]);
        await h.close(tester);
      });
    });

    testWidgets('a computer stages picked files and sends them, with the '
        'text, from where they are', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      // "All devices" is open beside the list.
      expect(h.controller.openScope, Scope.allDevices);
      final before = h.controller.items.length;
      h.platform.filesToPick = ['/Users/me/report.pdf'];
      await tester.tap(find.byTooltip('Add files'));
      await tester.pump();
      await tester.pump();
      expect(find.text('report.pdf'), findsOneWidget);
      expect(h.controller.items, hasLength(before));
      // The cursor is in the text field.
      final field = tester.widget<TextField>(find.byType(TextField));
      expect(field.focusNode!.hasFocus, isTrue);

      await tester.enterText(find.byType(TextField), 'the report');
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(h.backend.movedPaths, isEmpty);
      final sent = h.controller.items.whereType<FileItem>().last;
      expect(sent.localPath, '/Users/me/report.pdf');
      expect(sent.toAll, isTrue);
      expect(sent.otherRecipients, hasLength(3));
      final text = h.controller.items.last as TextItem;
      expect(text.text, 'the report');
      expect(text.toAll, isTrue);
      expect(h.platform.discarded, isEmpty);
      await h.close(tester);
    });
  });

  testWidgets('a picture too big to decode goes to the system viewer', (
    tester,
  ) async {
    debugSafeToDecode = (_) async => false;
    addTearDown(() => debugSafeToDecode = null);
    final h = await pumpApp(tester, size: const Size(1200, 2400), open: _phone);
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

    testWidgets('a conversation shows the name without direction controls', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
      expect(find.text('No files to clear.'), findsOneWidget);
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

    testWidgets('a lot of space used: reminded once on the main screen', (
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

      await tester.tap(find.text('OK'));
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
        find.textContaining('This device is running low on space'),
        findsOneWidget,
      );
      await tester.tap(find.text('Free up space'));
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
          'Can’t reach the server. You can only share with devices on the '
          'same Wi-Fi network, or nearby devices with Bluetooth on.',
        ),
        findsOneWidget,
      );
      expect(find.textContaining('relay'), findsNothing);

      // The action opens the advanced settings, where the connection
      // choice is.
      await tester.tap(find.text('Check settings'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.byType(AdvancedSettingsPage), findsOneWidget);
      expect(find.text('Connection server'), findsOneWidget);
      await tester.pageBack();
      await tester.pumpAndSettle();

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
        find.textContaining('no longer paired with your other devices'),
        findsOneWidget,
      );
      expect(h.controller.items.length, before, reason: 'content kept');
      // No raw code or English core message on screen.
      expect(find.textContaining('removed_from_circle'), findsNothing);
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('circle-banner')),
          matching: find.text('Add device'),
        ),
        findsOneWidget,
      );
      await tester.tap(find.text('OK'));
      await tester.pump();
      expect(find.byKey(const ValueKey('circle-banner')), findsNothing);

      await h.close(tester);
    });
  });

  group('entry menus', () {
    FileItem fileNamed(Harness h, String name) => h.controller.items
        .whereType<FileItem>()
        .singleWhere((f) => f.name == name);
    TextItem firstText(Harness h) =>
        h.controller.openItems.whereType<TextItem>().first;

    testWidgets('computer: "…" opens the menu at once; a right-click inside '
        'an entry does not', (tester) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
      expect(_menuActions(tester), ['copy', 'delete', 'deleteEverywhere']);
      await _chooseFromMenu(tester, 'copy');
      expect(h.platform.copied, text.text);
      expect(find.text('Copied'), findsOneWidget);

      await _openEntryMenu(tester, deck.id);
      expect(_menuActions(tester), [
        'save',
        'openWith',
        'reveal',
        'delete',
        'deleteEverywhere',
      ]);
      expect(find.text('Save as…'), findsOneWidget);
      expect(find.text('Open with another app'), findsOneWidget);
      expect(find.text('Show in folder'), findsOneWidget);
      await _chooseFromMenu(tester, 'openWith');
      expect(h.platform.openedWith, [deck.localPath]);

      // "Show in folder": the stored file itself.
      await _openEntryMenu(tester, deck.id);
      await _chooseFromMenu(tester, 'reveal');
      expect(h.platform.revealed, [deck.localPath]);

      // A picture on its own.
      final photo = _file(h, await _singlePicture(tester, h));
      await _openEntryMenu(tester, photo.id);
      expect(_menuActions(tester), [
        'copyImage',
        'save',
        'openWith',
        'reveal',
        'delete',
        'deleteEverywhere',
      ]);
      expect(find.text('Copy image'), findsOneWidget);
      expect(find.text('Delete'), findsOneWidget);
      expect(find.text('Delete from all devices'), findsOneWidget);
      await _closeMenu(tester, desktop: true);

      // Sent from here: nothing to save.
      final sent = fileNamed(h, 'quarterly-report.xlsx');
      await _openEntryMenu(tester, sent.id);
      expect(_menuActions(tester), ['delete', 'deleteEverywhere']);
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

      // Pictures sent together: the grid's "…" acts on all of them.
      await h.open(tester, _phone);
      final first = fileNamed(h, 'IMG_20261114_164502.jpg');
      await _openGridMenu(tester, first.id);
      expect(_menuActions(tester), ['deleteAll', 'deleteAllEverywhere']);
      expect(find.text('Delete these 2 images'), findsOneWidget);
      expect(
        find.text('Delete these 2 images from all devices'),
        findsOneWidget,
      );
      await _closeMenu(tester, desktop: true);
      await h.close(tester);
    });

    testWidgets('phone: "…" opens a sheet from the bottom; a long-press '
        'inside an entry does not', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
        open: _laptop,
      );
      expect(find.byTooltip('Copy'), findsNothing);

      final text = firstText(h);
      await _openEntryMenu(tester, text.id);
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(_menuActions(tester), ['copy', 'delete', 'deleteEverywhere']);
      expect(find.byKey(const ValueKey('menu-cancel')), findsOneWidget);
      await _chooseFromMenu(tester, 'copy');
      expect(h.platform.copied, text.text);
      expect(find.byType(BottomSheet), findsNothing);

      final deck = fileNamed(h, 'review-deck-v3.pdf');
      await _openEntryMenu(tester, deck.id);
      expect(_menuActions(tester), [
        'save',
        'openWith',
        'delete',
        'deleteEverywhere',
      ]);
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
      // Empty space beside the laptop's entry (it is on the left) closes it.
      await tester.tapAt(Offset(412, tester.getCenter(_fileCard(deck.id)).dy));
      await tester.pump(const Duration(milliseconds: 400));

      // "Delete" takes it off this device at once; the others keep theirs.
      await _openEntryMenu(tester, deck.id);
      await _chooseFromMenu(tester, 'delete');
      expect(find.byType(AlertDialog), findsNothing);
      await tester.pump();
      expect(h.controller.items.any((i) => i.id == deck.id), isFalse);
      expect(h.controller.openItems.any((i) => i.id == deck.id), isFalse);
      expect(h.backend.deletedEverywhere, isEmpty);

      // "Delete from all devices" asks first.
      await _openEntryMenu(tester, text.id);
      await _chooseFromMenu(tester, 'deleteEverywhere');
      expect(find.text('Delete from all devices?'), findsOneWidget);
      await tester.tap(
        find.descendant(
          of: find.byType(AlertDialog),
          matching: find.text('Cancel'),
        ),
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(h.controller.openItems.any((i) => i.id == text.id), isTrue);
      await _openEntryMenu(tester, text.id);
      await _chooseFromMenu(tester, 'deleteEverywhere');
      await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(h.controller.openItems.any((i) => i.id == text.id), isFalse);
      expect(h.backend.deletedEverywhere, [text.id]);
      await h.close(tester);
    });

    testWidgets('copy image puts the picture on the clipboard and says so', (
      tester,
    ) async {
      var safe = true;
      debugSafeToDecode = (_) async => safe;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
      final photo = _file(h, await _singlePicture(tester, h));

      await _openEntryMenu(tester, photo.id);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, [photo.localPath]);
      expect(find.text('Image copied'), findsOneWidget);

      // The system refused.
      h.platform.copyImageResult = false;
      await _openEntryMenu(tester, photo.id);
      await _chooseFromMenu(tester, 'copyImage');
      expect(find.text('This image couldn’t be copied.'), findsOneWidget);

      // Too big to decode here: not even tried on a computer.
      safe = false;
      h.platform.copiedImages.clear();
      await _openEntryMenu(tester, photo.id);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, isEmpty);
      expect(find.text('This image couldn’t be copied.'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('Android copies a picture without decoding it', (tester) async {
      debugSafeToDecode = (_) async => false;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(420, 2400),
        open: _laptop,
      );
      final photo = _file(h, await _singlePicture(tester, h));
      await _openEntryMenu(tester, photo.id);
      expect(_menuActions(tester), [
        'copyImage',
        'save',
        'openWith',
        'delete',
        'deleteEverywhere',
      ]);
      await _chooseFromMenu(tester, 'copyImage');
      expect(h.platform.copiedImages, [photo.localPath]);
      expect(find.text('Image copied'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('the hand pointer over clickable things on a computer', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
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
        await cursorOver(find.byTooltip('Add files')),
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _phone,
      );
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
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _phone,
      );
      await openPicture(tester, h);
      await _rightClick(
        tester,
        find.byKey(const ValueKey('image-viewer-picture')),
      );
      expect(find.byType(BottomSheet), findsNothing);
      expect(_menuRouteDuration(tester), Duration.zero);
      expect(_menuActions(tester), [
        'copyImage',
        'save',
        'openWith',
        'reveal',
        'delete',
        'deleteEverywhere',
      ]);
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
      expect(_menuActions(tester), [
        'copyImage',
        'save',
        'openWith',
        'reveal',
        'delete',
        'deleteEverywhere',
      ]);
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
        open: _phone,
      );
      const spot = Offset(210, 1200);
      await openPicture(tester, h);
      await tester.longPressAt(spot);
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.byType(BottomSheet), findsOneWidget);
      expect(_menuActions(tester), [
        'copyImage',
        'save',
        'openWith',
        'delete',
        'deleteEverywhere',
      ]);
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
    testWidgets('a send that fails puts the text back in the send box', (
      tester,
    ) async {
      final h = await pumpApp(tester);
      final field = find.byType(TextField);
      h.backend.failNextSend = 'io';
      await tester.enterText(field, 'keep me');
      await tester.pump();
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(tester.widget<TextField>(field).controller!.text, 'keep me');
      expect(
        h.controller.items.any((i) => i is TextItem && i.text == 'keep me'),
        isFalse,
      );

      // Sending again works and empties the box.
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(tester.widget<TextField>(field).controller!.text, isEmpty);
      expect(
        h.controller.items.any((i) => i is TextItem && i.text == 'keep me'),
        isTrue,
      );
      await h.close(tester);
    });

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

    testWidgets('"Press Enter to send" can be turned off; the setting says '
        'which keys send then', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final row = find.byKey(const ValueKey('enter-sends-row'));
      expect(
        find.descendant(
          of: row,
          matching: find.text('Shift+Enter starts a new line.'),
        ),
        findsOneWidget,
      );
      await tester.ensureVisible(row);
      await tester.tap(find.byKey(const ValueKey('enter-sends')));
      await tester.pump();
      expect(h.controller.uiPrefs.enterSends, isFalse);
      expect(
        find.descendant(
          of: row,
          matching: find.text('Enter starts a new line. Ctrl+Enter sends.'),
        ),
        findsOneWidget,
      );

      await h.close(tester);
    });

    testWidgets('"Press Enter to send" off: the keys in the send box', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        uiPrefs: const UiPrefs(enterSends: false),
      );
      final field = find.byType(TextField);
      bool sent(String text) =>
          h.controller.items.any((i) => i is TextItem && i.text == text);
      await tester.enterText(field, 'first line');
      await tester.pump();

      // Enter is left to the text input, which starts a new line.
      final enter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      expect(enter, isFalse);
      expect(sent('first line'), isFalse);

      // Composing: Ctrl+Enter belongs to the input method too.
      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: 'first line\nni',
          selection: TextSelection.collapsed(offset: 13),
          composing: TextRange(start: 11, end: 13),
        ),
      );
      await tester.pump();
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      final composing = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();
      expect(composing, isFalse);
      expect(sent('first line\nni'), isFalse);

      tester.testTextInput.updateEditingValue(
        const TextEditingValue(
          text: 'first line\n你',
          selection: TextSelection.collapsed(offset: 12),
        ),
      );
      await tester.pump();
      // Shift+Enter is not a send either.
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      final shiftEnter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      expect(shiftEnter, isFalse);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      final ctrlEnter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();
      await tester.pump();
      expect(ctrlEnter, isTrue);
      expect(sent('first line\n你'), isTrue);
      expect(tester.widget<TextField>(field).controller!.text, isEmpty);
      await h.close(tester);
    });

    testWidgets('Mac with "Press Enter to send" off: Command+Enter sends', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        mac: true,
        uiPrefs: const UiPrefs(enterSends: false),
      );
      final field = find.byType(TextField);
      bool sent(String text) =>
          h.controller.items.any((i) => i is TextItem && i.text == text);
      await tester.enterText(field, 'from the mac');
      await tester.pump();
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      final ctrlEnter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();
      expect(ctrlEnter, isFalse);
      expect(sent('from the mac'), isFalse);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      final cmdEnter = await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pump();
      await tester.pump();
      expect(cmdEnter, isTrue);
      expect(sent('from the mac'), isTrue);
      await h.close(tester);
    });
  });

  group('notification settings', () {
    testWidgets('"Notify about new messages" off: no notification for new '
        'messages, still one for a pairing request', (tester) async {
      final h = await pumpApp(tester, tab: 2, size: const Size(1200, 2600));
      final content = find.byKey(const ValueKey('notification-content'));
      expect(tester.widget<FbSwitch>(content).onChanged, isNotNull);
      final notify = find.byKey(const ValueKey('notify-messages'));
      await tester.ensureVisible(notify);
      await tester.tap(notify);
      await tester.pump();
      expect(h.controller.uiPrefs.notifyMessages, isFalse);
      expect(
        find.text('Requests to add a device are still shown.'),
        findsOneWidget,
      );
      // Nothing to show content in.
      expect(tester.widget<FbSwitch>(content).onChanged, isNull);

      h.platform.foreground = false;
      final before = h.platform.notifications.length;
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'quiet please');
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.maxDelay);
      expect(h.platform.notifications.length, before);

      h.backend.simulatePairingRequest(
        name: 'New tablet',
        platform: DevicePlatform.android,
      );
      await tester.pump();
      await tester.pump();
      expect(h.platform.notifications.length, before + 1);
      expect(h.platform.notifications.last.important, isTrue);
      await h.close(tester);
    });

    testWidgets('"Show content" off: the device name and a count, not the '
        'text or the file name', (tester) async {
      final h = await pumpApp(
        tester,
        uiPrefs: const UiPrefs(notificationContent: false),
      );
      h.platform.foreground = false;
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'secret plans');
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.quietPeriod);
      var shown = h.platform.notifications.last;
      expect(shown.title, 'Work laptop');
      expect(shown.body, 'New message');

      h.backend.simulateIncomingFile(
        FakeBackend.laptopId,
        'secret.pdf',
        2 << 30,
      );
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.quietPeriod);
      shown = h.platform.notifications.last;
      expect(shown.title, 'Work laptop');
      expect(shown.body, 'New message');

      // Two messages close together: one notification with the count.
      final before = h.platform.notifications.length;
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'one');
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'two');
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.quietPeriod);
      expect(h.platform.notifications.length, before + 1);
      shown = h.platform.notifications.last;
      expect(shown.title, 'Work laptop');
      expect(shown.body, '2 new messages');
      expect(
        h.platform.notifications.any(
          (n) =>
              n.body.contains('secret') || n.body == 'one' || n.body == 'two',
        ),
        isFalse,
      );
      await h.close(tester);
    });

    testWidgets('iPhone: the switches are not applied (the system decides)', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        size: const Size(390, 900),
        desktop: false,
        ios: true,
        uiPrefs: const UiPrefs(
          notifyMessages: false,
          notificationContent: false,
        ),
      );
      h.platform.foreground = false;
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'hello phone');
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.quietPeriod);
      expect(h.platform.notifications.last.body, 'hello phone');
      await h.close(tester);
    });

    testWidgets('pictures sent together: one notification, and none for '
        'each saved file', (tester) async {
      final h = await pumpApp(tester);
      h.platform.foreground = false;
      final before = h.platform.notifications.length;
      for (var i = 1; i <= 4; i++) {
        h.backend.simulateIncomingFile(
          FakeBackend.laptopId,
          'beach_$i.jpg',
          1000,
          batch: 'b1',
        );
        await tester.pump();
      }
      await tester.pump();
      // Nothing yet: more may come.
      expect(h.platform.notifications.length, before);
      await tester.pump(NoticeBatcher.maxDelay);
      final shown = h.platform.notifications.sublist(before);
      expect(
        h.controller.items.whereType<FileItem>().where(
          (f) => f.batchId == 'b1' && f.state == FileState.done,
        ),
        hasLength(4),
      );
      expect(shown, hasLength(1));
      expect(shown.single.title, 'Work laptop');
      expect(shown.single.body, '4 new messages');
      await h.close(tester);
    });
  });

  group('conversation', () {
    TextItem textBy(Harness h, String author) => h.controller.openItems
        .whereType<TextItem>()
        .lastWhere((t) => t.id.author == author);

    String? statusOf(WidgetTester tester, ItemId id) => tester
        .widget<Text>(find.byKey(ValueKey('delivery-${id.author}-${id.seq}')))
        .data;

    testWidgets('messages use the full width; this device outlined', (
      tester,
    ) async {
      for (final size in [const Size(1200, 2400), const Size(420, 2400)]) {
        final h = await pumpApp(
          tester,
          size: size,
          desktop: size.width > 700,
          open: _phone,
        );
        final mineItem = textBy(h, FakeBackend.selfId);
        final mine = _textCard(mineItem.id);
        final theirs = _textCard(textBy(h, FakeBackend.phoneId).id);
        // Not left and right: both start and end at the same place, and
        // take most of the row.
        expect(tester.getTopLeft(mine).dx, tester.getTopLeft(theirs).dx);
        expect(tester.getTopRight(mine).dx, tester.getTopRight(theirs).dx);
        final span = tester.getSize(mine).width;
        expect(span, greaterThan(size.width > 700 ? 400 : size.width * 0.9));
        final context = tester.element(mine);
        BoxDecoration deco(Finder f) =>
            tester.widget<Container>(f).decoration! as BoxDecoration;
        expect(deco(mine).color, Colors.transparent);
        expect((deco(mine).border! as Border).top.color, context.fb.line);
        expect(deco(theirs).color, context.fb.paper);
        // The "…" is inside the card, at its end.
        final mineMore = find.byKey(
          ValueKey('more-${FakeBackend.selfId}-${mineItem.id.seq}'),
        );
        expect(find.descendant(of: mine, matching: mineMore), findsOneWidget);
        expect(
          tester.getCenter(mineMore).dx,
          greaterThan(tester.getTopRight(mine).dx - 40),
        );
        await h.close(tester);
      }
    });

    testWidgets('a web address in a text opens on a tap', (tester) async {
      final h = await pumpApp(tester, size: const Size(420, 900), open: _phone);
      h.backend.simulateIncomingText(
        FakeBackend.phoneId,
        'https://a.io/b?c=1 ok ok',
      );
      await tester.pump();
      await tester.pump();
      final text = find.descendant(
        of: _textCard(textBy(h, FakeBackend.phoneId).id),
        matching: find.byType(SelectableText),
      );
      // On the address (the text starts with it), then on the words after
      // it (the test font's characters are as wide as the font size, 15).
      await tester.tapAt(tester.getTopLeft(text) + const Offset(30, 10));
      await tester.pump(const Duration(milliseconds: 500));
      expect(h.platform.openedLinks, ['https://a.io/b?c=1']);
      await tester.tapAt(tester.getTopLeft(text) + const Offset(19.5 * 15, 10));
      await tester.pump(const Duration(milliseconds: 500));
      expect(h.platform.openedLinks, hasLength(1));
      await h.close(tester);
    });

    testWidgets('long text is folded; "Show all" opens it whole', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 2400),
        open: _phone,
      );
      final long = [for (var i = 1; i <= 30; i++) 'line $i'].join('\n');
      h.backend.simulateIncomingText(FakeBackend.phoneId, long);
      await tester.pump();
      await tester.pump();
      final item = textBy(h, FakeBackend.phoneId);
      final key = '${item.id.author}-${item.id.seq}';
      final folded = find.byKey(ValueKey('folded-$key'));
      expect(folded, findsOneWidget);
      expect(tester.widget<Text>(folded).maxLines, TextEntryCard.foldedLines);
      // Short texts stay whole and selectable.
      expect(
        find.descendant(
          of: _textCard(textBy(h, FakeBackend.selfId).id),
          matching: find.byType(SelectableText),
        ),
        findsOneWidget,
      );

      await tester.tap(find.byKey(ValueKey('show-all-$key')));
      await tester.pumpAndSettle();
      expect(find.byType(FullTextPage), findsOneWidget);
      expect(
        tester.widget<LinkedText>(find.byKey(const ValueKey('full-text'))).text,
        long,
      );
      await tester.tap(find.byKey(const ValueKey('full-text-copy')));
      await tester.pump();
      expect(h.platform.copied, long);
      await h.close(tester);
    });

    testWidgets('one device: one word under each message sent from here', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400), open: _nas);

      // The seeded question is in the home server's mailbox: "Sent".
      final question = textBy(h, FakeBackend.selfId);
      expect(statusOf(tester, question.id), 'Sent');

      // Without the mailbox it waits for the device.
      h.backend.serverMailbox = false;
      final id = await h.controller.sendText(
        'are you up?',
        const SendTo.devices([FakeBackend.nasId]),
      );
      await tester.pump();
      await tester.pump();
      expect(statusOf(tester, id), 'Waiting for it to come online');

      // It comes online and confirms both.
      h.backend.simulatePeerState(FakeBackend.nasId, PeerConnection.direct);
      await tester.pump();
      await tester.pump();
      expect(statusOf(tester, id), 'Delivered');
      expect(statusOf(tester, question.id), 'Delivered');

      // Thirty days without getting there; or refused.
      h.backend.simulateDelivery(id, FakeBackend.nasId, DeliveryState.expired);
      await tester.pump();
      await tester.pump();
      expect(statusOf(tester, id), 'Not delivered');
      h.backend.simulateDelivery(id, FakeBackend.nasId, DeliveryState.refused);
      await tester.pump();
      await tester.pump();
      expect(statusOf(tester, id), 'Couldn’t be sent');

      // A file the other device has whole: "Delivered". Nothing under what
      // arrived from it.
      await h.open(tester, _laptop);
      final report = h.controller.openItems.whereType<FileItem>().firstWhere(
        (f) => f.isMine,
      );
      expect(statusOf(tester, report.id), 'Delivered');
      final deck = h.controller.openItems.whereType<FileItem>().firstWhere(
        (f) => !f.isMine,
      );
      expect(
        find.byKey(ValueKey('delivery-${deck.id.author}-${deck.id.seq}')),
        findsNothing,
      );
      await h.close(tester);
    });

    testWidgets('to all devices: "Delivered 2/3", a tap shows each device; '
        'a file shows each download', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      expect(h.controller.openScope, Scope.allDevices);
      // The seeded message: the phone and the laptop have it, the home
      // server's copy waits in its mailbox.
      final ferry = textBy(h, FakeBackend.selfId);
      expect(statusOf(tester, ferry.id), 'Delivered 2/3');

      final id = (await h.controller.sendFiles([
        '/tmp/report.pdf',
      ], SendTo.all)).single;
      await tester.pump();
      await tester.pump();
      final card = _fileCard(id);
      await tester.ensureVisible(card);
      // A file counts once a device has all of it.
      expect(statusOf(tester, id), 'Delivered 0/3');
      expect(find.textContaining('Sending to'), findsNothing);

      h.backend.simulateUpload(
        id,
        FakeBackend.phoneId,
        sent: 25 << 20,
        total: 50 << 20,
      );
      await tester.pump();
      await tester.pump();
      expect(
        find.descendant(of: card, matching: find.text('Sending to Pixel 8')),
        findsOneWidget,
      );
      expect(find.text('25.0 / 50.0 MB'), findsOneWidget);
      h.backend.simulateUpload(
        id,
        FakeBackend.phoneId,
        sent: 50 << 20,
        total: 50 << 20,
        state: UploadState.done,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Sending to Pixel 8'), findsNothing);
      expect(statusOf(tester, id), 'Delivered 1/3');

      // Cut off midway: the bar goes, nothing is claimed.
      h.backend.simulateUpload(
        id,
        FakeBackend.laptopId,
        sent: 1 << 20,
        total: 50 << 20,
        uploadId: 2,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Sending to Work laptop'), findsOneWidget);
      h.backend.simulateUpload(
        id,
        FakeBackend.laptopId,
        sent: 2 << 20,
        total: 50 << 20,
        uploadId: 2,
        state: UploadState.aborted,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('Sending to Work laptop'), findsNothing);

      // A tap shows each device.
      await tester.tap(
        find.byKey(ValueKey('delivery-open-${id.author}-${id.seq}')),
      );
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byKey(const ValueKey('delivery-details')), findsOneWidget);
      Finder rowSays(String device, String text) => find.descendant(
        of: find.byKey(ValueKey('delivery-row-$device')),
        matching: find.textContaining(text),
      );
      expect(rowSays(FakeBackend.phoneId, 'Delivered'), findsOneWidget);
      expect(rowSays(FakeBackend.laptopId, 'Sent'), findsOneWidget);
      expect(rowSays(FakeBackend.nasId, 'Sent'), findsOneWidget);
      expect(rowSays(FakeBackend.nasId, 'Home server'), findsOneWidget);
      await tester.tap(find.text('Close'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));

      // A device it will not reach is said too.
      h.backend.simulateDelivery(id, FakeBackend.nasId, DeliveryState.expired);
      await tester.pump();
      await tester.pump();
      expect(statusOf(tester, id), 'Delivered 1/3 · 1 not delivered');
      // A device that left is no longer counted.
      h.backend.simulateRemoved(FakeBackend.nasId);
      await tester.pump();
      await tester.pump();
      expect(statusOf(tester, ferry.id), 'Delivered 2/2');
      await h.close(tester);
    });

    testWidgets('messages land in their own conversation: unread on the '
        'list, a notification titled with the device, a tap opens it', (
      tester,
    ) async {
      final h = await pumpApp(tester, open: _phone);
      final laptopBadge = find.byKey(ValueKey('unread-${_laptop.key}'));
      h.platform.foreground = false;

      h.backend.simulateIncomingText(FakeBackend.laptopId, 'from the laptop');
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.quietPeriod);
      // Not in the conversation with the phone; unread on the laptop's row.
      expect(
        h.controller.openItems.any(
          (i) => i is TextItem && i.text == 'from the laptop',
        ),
        isFalse,
      );
      expect(h.controller.unread[_laptop], 1);
      expect(
        find.descendant(of: laptopBadge, matching: find.text('1')),
        findsOneWidget,
      );
      final toLaptop = h.platform.notifications.last;
      expect(toLaptop.title, 'Work laptop');
      expect(toLaptop.body, 'from the laptop');
      expect(toLaptop.target, _laptop.key);

      // Sent to all devices: the "All devices" conversation.
      h.backend.simulateIncomingText(
        FakeBackend.phoneId,
        'to everyone',
        toAll: true,
      );
      await tester.pump();
      await tester.pump();
      await tester.pump(NoticeBatcher.quietPeriod);
      final toAll = h.platform.notifications.last;
      expect(toAll.title, 'Pixel 8');
      expect(toAll.target, Scope.allDevices.key);
      expect(toAll.id, isNot(toLaptop.id));
      expect(h.controller.unread[Scope.allDevices], 1);

      // A tap on the notification opens that conversation; it is read.
      h.platform.foreground = true;
      h.platform.notificationTapController.add(_laptop.key);
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(h.controller.openScope, _laptop);
      expect(h.controller.unread[_laptop], isNull);
      expect(laptopBadge, findsNothing);
      expect(
        h.controller.openItems.whereType<TextItem>().last.text,
        'from the laptop',
      );

      // A tap carries outside data: only conversations this device has.
      for (final made in [
        'with:${'ab' * 32}',
        'with:../../etc',
        'nonsense',
        'with:${FakeBackend.phoneId.toUpperCase()}',
      ]) {
        expect(conversationFromTap(h.controller, made), isNull, reason: made);
        h.platform.notificationTapController.add(made);
        await tester.pump();
        await tester.pump();
        expect(h.controller.openScope, _laptop, reason: made);
      }
      expect(conversationFromTap(h.controller, 'all'), Scope.allDevices);
      expect(conversationFromTap(h.controller, _phone.key), _phone);

      // What arrives in the open conversation is not unread.
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'seen at once');
      await tester.pump();
      await tester.pump();
      expect(h.controller.unread[_laptop], isNull);
      await h.close(tester);
    });

    testWidgets('messages from one device close together share one name', (
      tester,
    ) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      expect(h.controller.openScope, Scope.allDevices);
      int names(String name) => find
          .descendant(
            of: find.byType(ConversationPage),
            matching: find.text(name),
          )
          .evaluate()
          .length;
      final phone = names('Pixel 8');
      final laptop = names('Work laptop');

      // The phone has written nothing here for long: its own group.
      h.backend.simulateIncomingText(
        FakeBackend.phoneId,
        'one more thing',
        toAll: true,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('one more thing'), findsWidgets);
      expect(names('Pixel 8'), phone + 1);

      // A minute later: the same group.
      h.backend.simulateIncomingText(
        FakeBackend.phoneId,
        'and another',
        toAll: true,
      );
      await tester.pump();
      await tester.pump();
      expect(names('Pixel 8'), phone + 1);

      // Another device starts its own group; back to the phone, a new one.
      h.backend.simulateIncomingText(
        FakeBackend.laptopId,
        'from the laptop',
        toAll: true,
      );
      await tester.pump();
      await tester.pump();
      expect(names('Work laptop'), laptop + 1);
      h.backend.simulateIncomingText(
        FakeBackend.phoneId,
        'phone again',
        toAll: true,
      );
      await tester.pump();
      await tester.pump();
      expect(names('Pixel 8'), phone + 2);
      await h.close(tester);
    });

    testWidgets('pictures on their way are one grid from the start, with one '
        'line for all of them', (tester) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _phone,
      );

      // Twelve photos announced together, none of them here yet.
      final ids = [
        for (var i = 0; i < 12; i++)
          h.backend.simulateIncomingFile(
            FakeBackend.phoneId,
            'beach-$i.jpg',
            40 << 20,
            batch: 'beach',
          ),
      ];
      await tester.pump();
      await tester.pump();
      final grid = find.byKey(
        ValueKey('grid-${ids.first.author}-${ids.first.seq}'),
      );
      int tiles() => [
        for (final id in ids)
          if (find
              .descendant(of: grid, matching: _fileCard(id))
              .evaluate()
              .isNotEmpty)
            id,
      ].length;
      expect(grid, findsOneWidget);
      expect(tiles(), 9);
      expect(find.text('+3'), findsOneWidget);
      expect(
        find.descendant(of: grid, matching: find.byType(Hero)),
        findsNothing,
      );
      // No card per picture: no names, one line under the grid.
      expect(find.text('beach-0.jpg'), findsNothing);
      expect(find.text('0 of 12 received'), findsOneWidget);

      // "Cancel" stops all of them; "Download" brings them all back.
      await tester.tap(
        find.byKey(
          ValueKey('grid-cancel-${ids.first.author}-${ids.first.seq}'),
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('12 images not downloaded'), findsOneWidget);
      expect(grid, findsOneWidget);
      FileState stateOf(ItemId id) => h.controller.openItems
          .whereType<FileItem>()
          .firstWhere((f) => f.id == id)
          .state;
      expect(ids.map(stateOf).toSet(), {FileState.remote});

      // A tap on an empty tile downloads that picture only.
      await tester.tap(_fileCard(ids[1]));
      await tester.pump();
      await tester.pump();
      expect(stateOf(ids[1]), FileState.transferring);
      expect(find.text('11 images not downloaded'), findsOneWidget);

      await tester.tap(
        find.byKey(
          ValueKey('grid-download-${ids.first.author}-${ids.first.seq}'),
        ),
      );
      await tester.pump();
      await tester.pump();
      expect(ids.map(stateOf).toSet(), {FileState.transferring});

      // All here: the pictures themselves, and nothing under the grid.
      for (
        var i = 0;
        i < 200 && ids.any((id) => stateOf(id) != FileState.done);
        i++
      ) {
        await tester.pump(const Duration(milliseconds: 250));
      }
      await tester.pump();
      expect(ids.map(stateOf).toSet(), {FileState.done});
      expect(
        find.descendant(of: grid, matching: find.byType(Hero)),
        findsNWidgets(9),
      );
      expect(find.textContaining('received'), findsNothing);
      expect(find.textContaining('not downloaded'), findsNothing);
      await h.close(tester);
    });

    testWidgets('pictures show as pictures; a batch as a grid with "+N"', (
      tester,
    ) async {
      debugSafeToDecode = (_) async => true;
      addTearDown(() => debugSafeToDecode = null);
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _phone,
      );

      // The two seeded photos were sent together: one grid, no names.
      final first = h.controller.openItems.whereType<FileItem>().firstWhere(
        (f) => f.name == 'IMG_20261114_164502.jpg',
      );
      final grid = find.byKey(
        ValueKey('grid-${first.id.author}-${first.id.seq}'),
      );
      expect(grid, findsOneWidget);
      expect(
        find.descendant(of: grid, matching: find.byType(Hero)),
        findsNWidgets(2),
      );
      expect(find.text('IMG_20261114_164502.jpg'), findsNothing);

      // A picture on its own: the picture, without its name and size.
      final single = await _singlePicture(tester, h, from: FakeBackend.phoneId);
      expect(_fileCard(single), findsOneWidget);
      expect(
        find.descendant(of: _fileCard(single), matching: find.byType(Hero)),
        findsOneWidget,
      );
      expect(find.text('whiteboard.png'), findsNothing);

      // Not here yet: a card with its name and what it waits for.
      h.backend.simulateIncomingFile(
        FakeBackend.phoneId,
        'later.jpg',
        80 << 20,
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('later.jpg'), findsOneWidget);

      // Eleven sent together from here: nine tiles, "+2" on the last.
      await h.controller.sendFiles([
        for (var i = 0; i < 11; i++) '/Users/me/Pictures/trip-$i.jpg',
      ], const SendTo.devices([FakeBackend.phoneId]));
      await tester.pump();
      await tester.pump();
      final trip = h.controller.openItems.whereType<FileItem>().firstWhere(
        (f) => f.name == 'trip-0.jpg',
      );
      final tripGrid = find.byKey(
        ValueKey('grid-${trip.id.author}-${trip.id.seq}'),
      );
      expect(tripGrid, findsOneWidget);
      expect(
        find.descendant(of: tripGrid, matching: find.byType(Hero)),
        findsNWidgets(9),
      );
      expect(find.text('+2'), findsOneWidget);
      // Sent from here: still at the start of the row, like everything else;
      // how far it got is said once for the whole batch.
      expect(tester.getTopLeft(tripGrid).dx, lessThan(800));
      // Just sent: on their way until the phone has them all.
      expect(statusOf(tester, trip.id), 'Sent');

      // A tap on a tile opens that picture in the viewer.
      await tester.tap(_fileCard(trip.id));
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byKey(const ValueKey('image-viewer')), findsOneWidget);
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 50));
      }

      // The grid's "…": "Delete" takes all of them off this device at once.
      await _openGridMenu(tester, trip.id);
      await _chooseFromMenu(tester, 'deleteAll');
      expect(find.byType(AlertDialog), findsNothing);
      await tester.pump();
      expect(
        h.controller.openItems.whereType<FileItem>().where(
          (f) => f.name.startsWith('trip-'),
        ),
        isEmpty,
      );
      expect(h.backend.deletedEverywhere, isEmpty);

      // "Delete from all devices" asks once for all of them.
      final walk = await h.controller.sendFiles([
        for (var i = 0; i < 3; i++) '/Users/me/Pictures/walk-$i.jpg',
      ], const SendTo.devices([FakeBackend.phoneId]));
      await tester.pump();
      await tester.pump();
      await _openGridMenu(tester, walk.first);
      await _chooseFromMenu(tester, 'deleteAllEverywhere');
      expect(
        find.text('Delete these 3 images from all devices?'),
        findsOneWidget,
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
      await tester.pump();
      await tester.pump();
      expect(h.backend.deletedEverywhere, walk);
      expect(
        h.controller.openItems.whereType<FileItem>().where(
          (f) => f.name.startsWith('walk-'),
        ),
        isEmpty,
      );
      await h.close(tester);
    });

    testWidgets('text stays still inside its entry on the way back to the '
        'latest', (tester) async {
      // The text in an entry sits in its own little scroll view. Without a
      // storage key of its own it read the timeline's saved scroll offset,
      // started that far down and sprang back: on iPhone and Mac the text
      // slid down inside its card while the timeline scrolled.
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(420, 760),
          desktop: false,
          ios: true,
          open: _laptop,
        );
        for (var i = 0; i < 40; i++) {
          h.backend.simulateIncomingText(FakeBackend.laptopId, 'note $i');
        }
        await tester.pump();
        await tester.pump();
        await tester.drag(find.byType(ListView), const Offset(0, 2400));
        await tester.pumpAndSettle();
        final jumpPill = find.byKey(const ValueKey('jump-latest'));
        expect(jumpPill, findsOneWidget);

        await tester.tap(jumpPill);
        var checked = 0;
        for (var i = 0; i < 25; i++) {
          await tester.pump(const Duration(milliseconds: 16));
          final inner = find.descendant(
            of: find.byType(TextEntryCard),
            matching: find.byType(Scrollable),
          );
          for (final e in inner.evaluate()) {
            final position = (e as StatefulElement).state as ScrollableState;
            expect(position.position.pixels, 0, reason: 'frame $i');
            checked++;
          }
        }
        expect(checked, greaterThan(0));
        await tester.pumpAndSettle();
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('scrolled up: new messages are counted on a pill that brings '
        'the latest back', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 760),
        desktop: false,
        open: _laptop,
      );
      for (var i = 0; i < 20; i++) {
        h.backend.simulateIncomingText(FakeBackend.laptopId, 'note $i');
      }
      await tester.pump();
      await tester.pump();
      final newPill = find.byKey(const ValueKey('new-entries'));
      final jumpPill = find.byKey(const ValueKey('jump-latest'));
      expect(newPill, findsNothing);
      expect(jumpPill, findsNothing);

      // A little way up.
      await tester.drag(find.byType(ListView), const Offset(0, 300));
      await tester.pumpAndSettle();
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'are you there?');
      await tester.pump();
      await tester.pump();
      expect(newPill, findsOneWidget);
      expect(find.text('1 new message'), findsOneWidget);
      // One written while this device was away goes in at the time it was
      // written, not at the end: counted too.
      h.backend.simulateIncomingText(
        FakeBackend.laptopId,
        'written earlier',
        at: DateTime.now().subtract(const Duration(minutes: 3)),
      );
      await tester.pump();
      await tester.pump();
      expect(find.text('2 new messages'), findsOneWidget);
      h.backend.simulateIncomingText(FakeBackend.laptopId, 'hello?');
      await tester.pump();
      await tester.pump();
      expect(find.text('3 new messages'), findsOneWidget);
      // Elsewhere: not counted here.
      h.backend.simulateIncomingText(FakeBackend.phoneId, 'not for this one');
      await tester.pump();
      await tester.pump();
      expect(find.text('3 new messages'), findsOneWidget);

      await tester.tap(newPill);
      await tester.pumpAndSettle();
      expect(newPill, findsNothing);
      expect(find.text('hello?'), findsOneWidget);
      expect(
        tester.getBottomLeft(find.text('hello?')).dy,
        lessThan(tester.getTopLeft(find.byType(Composer)).dy),
      );

      // Far up: a plain way back.
      await tester.drag(find.byType(ListView), const Offset(0, 1600));
      await tester.pumpAndSettle();
      expect(jumpPill, findsOneWidget);
      expect(find.text('Back to latest'), findsOneWidget);
      await tester.tap(jumpPill);
      await tester.pumpAndSettle();
      expect(jumpPill, findsNothing);

      // Sending from here while scrolled up goes back to the latest.
      await tester.drag(find.byType(ListView), const Offset(0, 300));
      await tester.pumpAndSettle();
      await h.controller.sendText(
        'my own note',
        const SendTo.devices([FakeBackend.laptopId]),
      );
      await tester.pump();
      await tester.pumpAndSettle();
      expect(newPill, findsNothing);
      expect(find.text('my own note'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('the send box says where it goes, with no key hints', (
      tester,
    ) async {
      final h = await pumpApp(tester);
      expect(find.text('Send to all your devices'), findsOneWidget);
      expect(find.textContaining('Shift+Enter'), findsNothing);
      await h.open(tester, _phone);
      expect(find.text('Message Pixel 8'), findsOneWidget);
      await h.close(tester);
    });
  });

  group('devices', () {
    testWidgets('a web device: globe, "Web browser", no Wi-Fi hint', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
        others: 4,
      );
      final row = find.byKey(const ValueKey('device-row-${FakeBackend.webId}'));
      expect(
        find.descendant(
          of: row,
          matching: find.byIcon(Icons.language_outlined),
        ),
        findsOneWidget,
      );

      await tester.tap(row);
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsOneWidget);
      expect(find.text('Web browser'), findsOneWidget);
      expect(find.textContaining('A browser always connects'), findsOneWidget);
      expect(find.textContaining('same Wi-Fi'), findsNothing);

      h.backend.simulatePeerState(FakeBackend.webId, PeerConnection.offline);
      await tester.pumpAndSettle();
      expect(find.textContaining('web page is open'), findsOneWidget);
      expect(find.textContaining('Bluetooth'), findsNothing);
      await h.close(tester);
    });

    testWidgets('a row opens the device\'s page; removing it goes back', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      // No "…" on the rows any more.
      expect(find.byTooltip('More'), findsNothing);

      await tester.tap(
        find.byKey(const ValueKey('device-row-${FakeBackend.laptopId}')),
      );
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsOneWidget);
      expect(find.text('Windows PC'), findsOneWidget);
      expect(find.text('Connected, slower'), findsOneWidget);
      expect(find.textContaining('same Wi-Fi'), findsOneWidget);
      expect(find.text('Device ID'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('detail-remove')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      expect(find.byKey(const ValueKey('remove-confirm')), findsOneWidget);
      await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
      await tester.pump();
      await tester.pump();
      await tester.pumpAndSettle();
      expect(
        h.controller.others.map((m) => m.device.id),
        isNot(contains(FakeBackend.laptopId)),
      );
      expect(find.byType(DeviceDetailPage), findsNothing);
      expect(find.text('Work laptop removed'), findsOneWidget);
      await h.close(tester);
    });

    // The core says "the devices changed" before the removal returns, so the
    // device leaves the list while "Removing…" (which cannot be closed) is
    // still over its page. The page used to try to go back right then, which
    // did nothing, and stayed behind empty for good.
    Future<void> removeFromItsPage(WidgetTester tester, Harness h) async {
      h.backend.removeTakes = const Duration(seconds: 2);
      await tester.tap(find.byKey(const ValueKey('detail-remove')));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      // The device has left the list; the core has not answered yet.
      expect(
        h.controller.others.map((m) => m.device.id),
        isNot(contains(FakeBackend.laptopId)),
      );
      expect(find.byKey(const ValueKey('removing')), findsOneWidget);
      await tester.pump(const Duration(seconds: 2));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 600));
      expect(find.byKey(const ValueKey('removing')), findsNothing);
      expect(find.byType(DeviceDetailPage), findsNothing);
      expect(find.text('Work laptop removed'), findsOneWidget);
    }

    testWidgets('removing a device from its page goes back to the list even '
        'when the list changes before the removal returns', (tester) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      await tester.tap(
        find.byKey(const ValueKey('device-row-${FakeBackend.laptopId}')),
      );
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsOneWidget);
      await removeFromItsPage(tester, h);
      expect(
        find.byKey(const ValueKey('device-row-${FakeBackend.phoneId}')),
        findsOneWidget,
      );
      expect(
        find.byKey(const ValueKey('device-row-${FakeBackend.laptopId}')),
        findsNothing,
      );
      await h.close(tester);
    });

    testWidgets('removing a device from the page opened from its '
        'conversation on a phone closes "Removing…" too', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 900),
        desktop: false,
      );
      await h.controller.openConversation(_laptop);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('conversation-header')));
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsOneWidget);
      await removeFromItsPage(tester, h);
      await h.close(tester);
    });

    testWidgets('each way of being connected has its own glyph and words', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 1);
      Future<void> shows(PeerConnection c, String label, String detail) async {
        h.backend.simulatePeerState(FakeBackend.laptopId, c);
        await tester.pump();
        await tester.pump();
        await tester.tap(
          find.byKey(const ValueKey('device-row-${FakeBackend.laptopId}')),
        );
        await tester.pumpAndSettle();
        final page = find.byType(DeviceDetailPage);
        expect(
          find.descendant(of: page, matching: find.text(label)),
          findsOneWidget,
        );
        expect(
          find.descendant(of: page, matching: find.textContaining(detail)),
          findsOneWidget,
        );
        expect(
          tester
              .widget<RouteGlyph>(
                find.descendant(of: page, matching: find.byType(RouteGlyph)),
              )
              .connection,
          c,
        );
        await tester.pageBack();
        await tester.pumpAndSettle();
      }

      await shows(
        PeerConnection.bluetooth,
        'Connected, slower',
        'Connected over Bluetooth, which is slower',
      );
      await shows(
        PeerConnection.relay,
        'Connected, slower',
        'Connected through a server',
      );
      await shows(
        PeerConnection.direct,
        'Connected',
        'Connected directly, at full speed',
      );
      await h.close(tester);
    });

    testWidgets('an offline device says when it was last seen', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      final server = h.controller.others.firstWhere(
        (m) => m.connection == PeerConnection.offline,
      );
      await tester.tap(find.byKey(ValueKey('device-row-${server.device.id}')));
      await tester.pumpAndSettle();
      expect(find.text('Not connected'), findsOneWidget);
      expect(find.text('Last seen'), findsOneWidget);
      expect(find.text('3 hours ago'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('the pencil on "This device" renames it right away', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 1);
      final pencil = find.byKey(const ValueKey('rename-self'));
      expect(tester.widget<IconButton>(pencil).tooltip, 'Rename');
      await tester.tap(pencil);
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsNothing);
      await tester.enterText(
        find.byKey(const ValueKey('rename-field')),
        'Studio PC',
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Save'));
      await tester.pumpAndSettle();
      expect(h.controller.self!.name, 'Studio PC');
      await h.close(tester);
    });

    testWidgets('a name another device has gets a quiet hint; it can still '
        'be saved', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      await tester.tap(find.byKey(const ValueKey('rename-self')));
      await tester.pumpAndSettle();
      final field = find.byKey(const ValueKey('rename-field'));
      final hint = find.byKey(const ValueKey('rename-duplicate'));
      expect(hint, findsNothing);
      await tester.enterText(field, ' work LAPTOP ');
      await tester.pump();
      expect(hint, findsOneWidget);
      expect(find.text('Another device already has this name'), findsOneWidget);
      await tester.enterText(field, 'Work laptop 2');
      await tester.pump();
      expect(hint, findsNothing);
      // This device's own name is not another device's.
      await tester.enterText(field, 'Test PC');
      await tester.pump();
      expect(hint, findsNothing);

      await tester.enterText(field, 'Work laptop');
      await tester.pump();
      expect(hint, findsOneWidget);
      await tester.tap(find.widgetWithText(FilledButton, 'Save'));
      await tester.pumpAndSettle();
      expect(h.controller.self!.name, 'Work laptop');
      await h.close(tester);
    });

    testWidgets('this device keeps its ID in view; its page renames it', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 1);
      expect(find.text('Device ID'), findsOneWidget);

      await tester.tap(find.byKey(const ValueKey('device-row-self')));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('detail-remove')), findsNothing);
      await tester.tap(find.byKey(const ValueKey('detail-rename')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const ValueKey('rename-field')),
        'Studio PC',
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Save'));
      await tester.pumpAndSettle();
      expect(h.controller.self!.name, 'Studio PC');
      expect(find.byKey(const ValueKey('detail-name')), findsOneWidget);
      expect(
        tester.widget<Text>(find.byKey(const ValueKey('detail-name'))).data,
        'Studio PC',
      );
      await h.close(tester);
    });

    testWidgets('a device\'s page opens the conversation with it', (
      tester,
    ) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      await tester.tap(
        find.byKey(const ValueKey('device-row-${FakeBackend.laptopId}')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('detail-message')));
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.byType(DeviceDetailPage), findsNothing);
      expect(h.controller.openScope, _laptop);
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-title')))
            .data,
        'Work laptop',
      );
      expect(find.text('Message Work laptop'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('a pairing request shows no fingerprint', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      h.backend.simulatePairingRequest(
        name: 'New tablet',
        platform: DevicePlatform.android,
      );
      await tester.pump();
      await tester.pump();
      final request = h.controller.pairingRequests.single;
      expect(find.text('New tablet wants to join'), findsWidgets);
      expect(find.text(request.device.shortId), findsNothing);
      expect(find.text('Allow'), findsWidgets);
      expect(find.text('Decline'), findsWidgets);
      await h.close(tester);
    });

    /// Opens "Add device" and lets both codes appear.
    Future<void> openAddDevice(WidgetTester tester) async {
      await tester.tap(find.text('Add device'));
      await tester.pump();
      await tester.pump();
      await tester.pump();
      // On a phone the page slides in.
      await tester.pump(const Duration(milliseconds: 600));
    }

    String shownCode(WidgetTester tester) =>
        tester.widget<Text>(find.byKey(const ValueKey('pair-code'))).data!;

    testWidgets('"add a device" is one page, the same on a computer and on a '
        'phone: this device\'s codes and a place for the other one\'s', (
      tester,
    ) async {
      for (final desktop in [true, false]) {
        final h = await pumpApp(
          tester,
          tab: 1,
          size: desktop ? const Size(1200, 900) : const Size(420, 900),
          desktop: desktop,
        );
        await openAddDevice(tester);
        // Nothing to choose between.
        expect(find.text('Invite from this device'), findsNothing);
        expect(find.text('Join another device'), findsNothing);
        expect(find.textContaining('Open Add device on both'), findsOneWidget);
        expect(find.byKey(const ValueKey('pair-qr')), findsOneWidget);
        expect(find.text('Copy pairing code'), findsOneWidget);
        expect(find.byType(TextField), findsOneWidget);
        expect(find.text('Add'), findsOneWidget);
        // No countdown and no "new code" button: the codes renew themselves.
        expect(find.textContaining('Valid for'), findsNothing);
        expect(find.text('Show new code'), findsNothing);
        await h.close(tester);
      }
    });

    testWidgets('the text code is shown in part only; "Copy pairing code" '
        'gives all of it, and it is not the QR code\'s ticket', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      await openAddDevice(tester);
      final text = h.backend.liveTickets[TicketKind.text]!.single;
      final qr = h.backend.liveTickets[TicketKind.qr]!.single;
      expect(text, isNot(qr));
      expect(
        tester.widget<QrView>(find.byKey(const ValueKey('pair-qr'))).data,
        qr,
      );

      // On screen: the start of the code and a row of dots.
      final shown = shownCode(tester);
      expect(shown, startsWith('ferrybeam:pair:'));
      expect(shown, endsWith('…••••••••'));
      final visible = shown.substring(0, shown.indexOf('…'));
      expect(text, startsWith(visible));
      expect(visible.length, lessThan(text.length ~/ 2));
      // The last 48 characters (where a ticket keeps its secret) are never
      // drawn: no text on the page holds the whole code, or its end.
      final tail = text.substring(text.length - 48);
      for (final widget in tester.widgetList<Text>(find.byType(Text))) {
        final drawn = widget.data ?? widget.textSpan?.toPlainText() ?? '';
        expect(drawn, isNot(contains(text)));
        expect(drawn, isNot(contains(tail)));
        expect(drawn, isNot(contains(qr)));
      }
      expect(find.byType(SelectableText), findsNothing);
      expect(visibleTicketPart(text), visible);
      // A short code shows nothing but the prefix.
      expect(
        visibleTicketPart('ferrybeam:pair:${'A' * 40}'),
        'ferrybeam:pair:',
      );
      expect(visibleTicketPart('something else'), '');

      await tester.tap(find.text('Copy pairing code'));
      await tester.pump();
      expect(h.platform.copied, text);
      await h.close(tester);
    });

    testWidgets('the QR code is replaced every half minute and the text code '
        'before its ten minutes are up; closing the page voids them', (
      tester,
    ) async {
      final h = await pumpApp(tester, tab: 1);
      await openAddDevice(tester);
      final tickets = h.backend.liveTickets;
      final firstQr = tickets[TicketKind.qr]!.single;
      final firstText = tickets[TicketKind.text]!.single;

      await tester.pump(const Duration(seconds: 31));
      await tester.pump();
      expect(tickets[TicketKind.qr], hasLength(2));
      expect(tickets[TicketKind.text], hasLength(1));
      expect(
        tester.widget<QrView>(find.byKey(const ValueKey('pair-qr'))).data,
        isNot(firstQr),
      );
      await tester.tap(find.text('Copy pairing code'));
      await tester.pump();
      expect(h.platform.copied, firstText);

      // (What is shown of two codes of one device looks the same: they
      // start alike. What gets copied is the new one.)
      await tester.pump(const Duration(minutes: 9, seconds: 30));
      await tester.pump();
      expect(tickets[TicketKind.text], hasLength(2));
      expect(tickets[TicketKind.text]!.last, isNot(firstText));
      await tester.tap(find.text('Copy pairing code'));
      await tester.pump();
      expect(h.platform.copied, tickets[TicketKind.text]!.last);

      expect(h.backend.ticketsVoided, 0);
      await tester.tap(find.byTooltip('Close'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(h.backend.ticketsVoided, 1);
      expect(tickets[TicketKind.qr], isEmpty);
      expect(tickets[TicketKind.text], isEmpty);
      // No timer of the page is left to make new ones.
      await tester.pump(const Duration(minutes: 1));
      expect(tickets[TicketKind.qr], isEmpty);
      await h.close(tester);
    });

    testWidgets('leaving the app does not void the codes: the copied text '
        'code still works; the QR code is off screen meanwhile and a new '
        'one shows as soon as the app is back on screen', (tester) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      await openAddDevice(tester);
      final tickets = h.backend.liveTickets;
      expect(tickets[TicketKind.qr], hasLength(1));
      expect(tickets[TicketKind.text], hasLength(1));
      final qrBefore = tickets[TicketKind.qr]!.single;
      final text = tickets[TicketKind.text]!.single;

      // Copied, to be sent from a chat app.
      await tester.tap(find.text('Copy pairing code'));
      await tester.pump();
      expect(h.platform.copied, text);

      // Another window in front, the notification shade down: still on
      // screen, nothing changes.
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      await tester.pump();
      expect(find.byKey(const ValueKey('pair-qr')), findsOneWidget);

      // To the chat app. Nothing is voided: the code on its way still
      // works. Only the QR code is taken off the page, and no new one is
      // made while the app is away.
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
      await tester.pump();
      expect(h.backend.ticketsVoided, 0);
      expect(tickets[TicketKind.text], contains(text));
      expect(find.byKey(const ValueKey('pair-qr')), findsNothing);
      await tester.pump(const Duration(minutes: 2));
      expect(tickets[TicketKind.qr], [qrBefore]);
      expect(tickets[TicketKind.text], [text]);
      expect(h.backend.ticketsVoided, 0);

      // Back on screen. `inactive` is enough (a Mac window that was
      // covered comes back like this, without the focus): a new QR code at
      // once, no spinner waiting for a click.
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(tickets[TicketKind.qr], hasLength(2));
      expect(find.byKey(const ValueKey('pair-qr-waiting')), findsNothing);
      expect(
        tester.widget<QrView>(find.byKey(const ValueKey('pair-qr'))).data,
        tickets[TicketKind.qr]!.last,
      );
      expect(tickets[TicketKind.qr]!.last, isNot(qrBefore));
      tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
      await tester.pump();
      await tester.pump();
      expect(tickets[TicketKind.qr], hasLength(2));
      // The text code is the same one, still not voided.
      expect(tickets[TicketKind.text], [text]);
      await tester.tap(find.text('Copy pairing code'));
      await tester.pump();
      expect(h.platform.copied, text);
      expect(h.backend.ticketsVoided, 0);
      // The QR code rotates again.
      await tester.pump(const Duration(seconds: 31));
      await tester.pump();
      expect(tickets[TicketKind.qr], hasLength(3));

      // Leaving the page is what voids them.
      await tester.pageBack();
      await tester.pump();
      await tester.pump(const Duration(seconds: 1));
      expect(find.text('Copy pairing code'), findsNothing);
      expect(h.backend.ticketsVoided, 1);
      expect(tickets[TicketKind.text], isEmpty);
      await h.close(tester);
    });

    testWidgets('a window hidden to the tray closes the page and voids its '
        'codes', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      await openAddDevice(tester);
      expect(find.text('Copy pairing code'), findsOneWidget);
      h.platform.windowHiddenController.add(null);
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.text('Copy pairing code'), findsNothing);
      expect(h.backend.ticketsVoided, greaterThanOrEqualTo(1));
      expect(h.backend.liveTickets[TicketKind.qr], isEmpty);
      expect(h.backend.liveTickets[TicketKind.text], isEmpty);
      await tester.pump(const Duration(minutes: 1));
      expect(h.backend.liveTickets[TicketKind.qr], isEmpty);
      await h.close(tester);
    });

    testWidgets('a code that was used up without a pairing is replaced at '
        'once', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      await openAddDevice(tester);
      final tickets = h.backend.liveTickets;
      final text = tickets[TicketKind.text]!.single;
      final qr = tickets[TicketKind.qr]!.single;

      // Somebody used the text code and got "both have devices already".
      h.backend.simulateTicketSpent(TicketKind.text);
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(tickets[TicketKind.text], hasLength(1));
      expect(tickets[TicketKind.text]!.single, isNot(text));
      expect(tickets[TicketKind.qr]!.single, qr);
      await tester.tap(find.text('Copy pairing code'));
      await tester.pump();
      expect(h.platform.copied, tickets[TicketKind.text]!.single);

      h.backend.simulateTicketSpent(TicketKind.qr);
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(tickets[TicketKind.qr]!.single, isNot(qr));
      expect(
        tester.widget<QrView>(find.byKey(const ValueKey('pair-qr'))).data,
        tickets[TicketKind.qr]!.single,
      );
      await h.close(tester);
    });

    testWidgets('pasting the other device\'s code adds it: the page closes '
        'and says which device was added', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      final before = h.controller.others.length;
      await openAddDevice(tester);
      await tester.enterText(
        find.byType(TextField),
        'ferrybeam:pair:AAAAAAAAAAAAAAAAAAAAAAAA',
      );
      await tester.pump();
      await tester.tap(find.text('Add'));
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('join-progress')), findsOneWidget);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      // This device had its devices already: it kept them, and the other
      // one came to it. Nobody was asked on the way.
      expect(h.controller.others.length, before + 1);
      expect(h.controller.pairingRequests, isEmpty);
      expect(find.text('Copy pairing code'), findsNothing);
      expect(find.text('Added “Study desktop”'), findsOneWidget);
      expect(h.backend.ticketsVoided, 1);
      await h.close(tester);
    });

    testWidgets('when another device uses this one\'s code, the page closes '
        'by itself and says which device was added', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      await openAddDevice(tester);
      h.backend.simulatePaired(
        name: 'New tablet',
        platform: DevicePlatform.android,
      );
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 400));
      expect(find.text('Copy pairing code'), findsNothing);
      expect(find.text('Added “New tablet”'), findsOneWidget);
      expect(
        h.controller.others.map((m) => m.device.name),
        contains('New tablet'),
      );
      expect(h.backend.ticketsVoided, 1);
      await h.close(tester);
    });

    testWidgets('a device that is busy with another pairing gets a short '
        'explanation', (tester) async {
      final h = await pumpApp(tester, tab: 1);
      await openAddDevice(tester);
      Future<void> tryToAdd(String code) async {
        h.backend.pairError = code;
        await tester.enterText(
          find.byType(TextField),
          'ferrybeam:pair:AAAAAAAAAAAAAAAAAAAAAAAA',
        );
        await tester.pump();
        await tester.ensureVisible(find.text('Add'));
        await tester.pump();
        await tester.tap(find.text('Add'));
        await tester.pump();
        await tester.pump(const Duration(seconds: 1));
        await tester.pump();
      }

      await tryToAdd('pairing_busy');
      expect(
        find.textContaining('Another attempt to add a device is still'),
        findsOneWidget,
      );
      // Still on the page, ready for another try.
      expect(find.text('Copy pairing code'), findsOneWidget);
      expect(find.text('Add'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('a pairing goes on when the page is closed: opened again, the '
        'page shows it under way and then why it failed', (tester) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      h.backend.pairError = 'pairing_interrupted';
      h.backend.pairDelay = const Duration(seconds: 3);
      await openAddDevice(tester);
      await tester.enterText(
        find.byType(TextField),
        'ferrybeam:pair:AAAAAAAAAAAAAAAAAAAAAAAA',
      );
      await tester.pump();
      await tester.ensureVisible(find.text('Add'));
      await tester.tap(find.text('Add'));
      await tester.pump();
      expect(find.byKey(const ValueKey('join-progress')), findsOneWidget);
      await tester.pageBack();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.byType(AddDeviceView), findsNothing);
      expect(h.controller.pairingInProgress, isNotNull);

      await openAddDevice(tester);
      expect(find.byKey(const ValueKey('join-progress')), findsOneWidget);
      expect(find.text('Add'), findsNothing);
      await tester.pump(const Duration(seconds: 3));
      await tester.pump();
      expect(find.byKey(const ValueKey('join-progress')), findsNothing);
      expect(
        find.textContaining('The connection to the other device was lost'),
        findsOneWidget,
      );
      expect(h.controller.pairingInProgress, isNull);
      await h.close(tester);
    });

    testWidgets('without any network, adding says so at once and the codes '
        'warn that they cannot be reached', (tester) async {
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      h.platform.network = false;
      await openAddDevice(tester);
      expect(find.byKey(const ValueKey('pair-invite-offline')), findsOneWidget);
      await tester.enterText(
        find.byType(TextField),
        'ferrybeam:pair:AAAAAAAAAAAAAAAAAAAAAAAA',
      );
      await tester.pump();
      await tester.ensureVisible(find.text('Add'));
      await tester.tap(find.text('Add'));
      await tester.pump();
      await tester.pump();
      expect(
        find.textContaining('Bluetooth is unavailable. Connect'),
        findsOneWidget,
      );
      // Not "waiting for the other device".
      expect(find.byKey(const ValueKey('join-progress')), findsNothing);

      // With the network back, the next code drops the warning.
      h.platform.network = true;
      await tester.pump(const Duration(seconds: 31));
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('pair-invite-offline')), findsNothing);
      await h.close(tester);
    });

    testWidgets('without any network but with Bluetooth, nothing warns and '
        'adding goes ahead', (tester) async {
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        bleChannel,
        (call) async => call.method == 'permission' ? 'granted' : null,
      );
      addTearDown(
        () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
          bleChannel,
          null,
        ),
      );
      final h = await pumpApp(
        tester,
        tab: 1,
        size: const Size(420, 900),
        desktop: false,
        ble: BleBridge(_IdleBleNode()),
      );
      await h.controller.enableBluetooth();
      expect(h.controller.bluetoothAttached, isTrue);
      h.platform.network = false;
      await openAddDevice(tester);
      expect(find.byKey(const ValueKey('pair-invite-offline')), findsNothing);

      h.backend.pairError = 'pairing_unreachable';
      await tester.enterText(
        find.byType(TextField),
        'ferrybeam:pair:AAAAAAAAAAAAAAAAAAAAAAAA',
      );
      await tester.pump();
      await tester.ensureVisible(find.text('Add'));
      await tester.tap(find.text('Add'));
      await tester.pump();
      await tester.pump();
      expect(find.textContaining('No network connection'), findsNothing);
      expect(find.byKey(const ValueKey('join-progress')), findsOneWidget);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      // Bluetooth was the only way: a failure to find the other device
      // says to bring the two close, with Bluetooth on.
      expect(
        find.textContaining('looked for the other device over Bluetooth'),
        findsOneWidget,
      );
      await h.close(tester);
    });
  });

  group('Mac', () {
    testWidgets('the autostart hint says menu bar on a Mac, tray elsewhere', (
      tester,
    ) async {
      var h = await pumpApp(tester, tab: 2, mac: true);
      expect(find.textContaining('menu bar'), findsOneWidget);
      expect(find.textContaining('tray'), findsNothing);
      await h.close(tester);

      h = await pumpApp(tester, tab: 2);
      expect(find.textContaining('tray'), findsOneWidget);
      expect(find.textContaining('menu bar'), findsNothing);
      await h.close(tester);
    });

    testWidgets('"Settings…" in the app menu opens the settings page', (
      tester,
    ) async {
      final h = await pumpApp(tester, mac: true);
      expect(h.platform.trayLabels['settings'], 'Settings…');
      expect(h.platform.trayLabels['closeWindow'], 'Close Window');
      expect(find.byKey(const ValueKey('open-advanced')), findsNothing);

      // Even with another page open on top.
      await tester.tap(find.byKey(const ValueKey('home-header')));
      await tester.pump();
      await tester.tap(
        find.byKey(const ValueKey('device-row-${FakeBackend.phoneId}')),
      );
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsOneWidget);

      h.platform.settingsRequestController.add(null);
      await tester.pump();
      await tester.pumpAndSettle();
      expect(find.byType(DeviceDetailPage), findsNothing);
      expect(find.byKey(const ValueKey('open-advanced')), findsOneWidget);
      await h.close(tester);
    });
  });

  group('Linux', () {
    testWidgets('autostart is named for signing in, without a place', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      final h = await pumpApp(tester, tab: 2);
      expect(find.text('Start when you sign in'), findsOneWidget);
      expect(find.textContaining('in the background'), findsOneWidget);
      expect(find.textContaining('Windows'), findsNothing);
      expect(find.textContaining('tray'), findsNothing);
      await h.close(tester);
      debugDefaultTargetPlatformOverride = null;
    });

    testWidgets('a program is never opened, and Windows is not mentioned', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.linux;
      addTearDown(() => debugDefaultTargetPlatformOverride = null);
      final h = await pumpApp(
        tester,
        size: const Size(1200, 2400),
        open: _laptop,
      );
      final cancelInDialog = find.descendant(
        of: find.byKey(const ValueKey('program-dialog')),
        matching: find.text('Cancel'),
      );
      final id = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'Tool.AppImage',
        5 * 1024 * 1024,
      );
      await tester.pump();
      await tester.pump();
      await tester.ensureVisible(_inChat(find.text('Tool.AppImage')));
      await tester.pump();
      await tester.tap(find.byKey(ValueKey('file-${id.author}-${id.seq}')));
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('program-dialog')), findsOneWidget);
      expect(
        find.text(
          'Opening it would run a program on your computer, so FerryBeam '
          'won’t open it. If you’re sure it’s safe, find it in its folder '
          'and open it yourself.',
        ),
        findsOneWidget,
      );
      expect(h.platform.previewed, isEmpty);
      await tester.tap(cancelInDialog);
      await tester.pump(const Duration(milliseconds: 400));

      // A package matched by its double suffix does not reach the native
      // side through "open with" either.
      final package = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'game-1.0-1-x86_64.pkg.tar.zst',
        4096,
      );
      await tester.pump();
      await tester.pump();
      final card = tester.element(
        find.byKey(ValueKey('file-${package.author}-${package.seq}')),
      );
      unawaited(FileActions.openWith(card, _file(h, package)));
      await tester.pump();
      await tester.pump();
      expect(h.platform.openedWith, isEmpty);
      expect(find.byKey(const ValueKey('program-dialog')), findsOneWidget);
      await tester.tap(cancelInDialog);
      await tester.pump(const Duration(milliseconds: 400));

      // An ordinary file still opens with one click.
      final pdf = h.backend.simulateReceivedFile(
        FakeBackend.laptopId,
        'notes.pdf',
        4096,
      );
      await tester.pump();
      await tester.pump();
      await tester.ensureVisible(_inChat(find.text('notes.pdf')));
      await tester.pump();
      await tester.tap(find.byKey(ValueKey('file-${pdf.author}-${pdf.seq}')));
      await tester.pump();
      await tester.pump();
      expect(h.platform.previewed, hasLength(1));
      expect(find.byKey(const ValueKey('program-dialog')), findsNothing);
      await h.close(tester);
      debugDefaultTargetPlatformOverride = null;
    });
  });

  group('paste into the send box', () {
    Future<void> paste(WidgetTester tester, {required bool mac}) async {
      final modifier = mac
          ? LogicalKeyboardKey.metaLeft
          : LogicalKeyboardKey.controlLeft;
      await tester.sendKeyDownEvent(modifier);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyV);
      await tester.sendKeyUpEvent(modifier);
      await tester.pump();
      await tester.pump();
    }

    testWidgets('Mac: Command-V stages files copied in Finder', (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.macOS;
      try {
        final h = await pumpApp(tester, mac: true);
        h.platform.clipboard = const SharedPayload(
          paths: ['/Users/me/Desktop/notes.pdf'],
        );
        await tester.tap(find.byType(TextField));
        await tester.pump();
        await paste(tester, mac: true);
        expect(find.text('notes.pdf'), findsOneWidget);
        expect(find.byTooltip('Remove'), findsOneWidget);

        // Text still pastes into the field.
        h.platform.clipboard = const SharedPayload(text: 'hello');
        await paste(tester, mac: true);
        expect(
          tester.widget<TextField>(find.byType(TextField)).controller!.text,
          'hello',
        );
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('many staged files scroll instead of growing the send box', (
      tester,
    ) async {
      final h = await pumpApp(tester);
      h.platform.clipboard = SharedPayload(
        paths: [
          for (var i = 0; i < 80; i++) 'C:\\Users\\me\\Desktop\\scan-$i.pdf',
        ],
      );
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await paste(tester, mac: false);
      final staged = find.byKey(const ValueKey('staged-files'));
      expect(tester.getSize(staged).height, lessThanOrEqualTo(103));
      expect(tester.takeException(), isNull);
      // The last one is reached by scrolling, and can still be removed.
      await tester.scrollUntilVisible(
        find.text('scan-79.pdf'),
        60,
        scrollable: find.descendant(
          of: staged,
          matching: find.byType(Scrollable),
        ),
      );
      expect(find.text('scan-79.pdf'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('Windows: Ctrl+V stages files', (tester) async {
      final h = await pumpApp(tester);
      h.platform.clipboard = const SharedPayload(
        paths: [r'C:\Users\me\Desktop\notes.pdf'],
      );
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await paste(tester, mac: false);
      expect(find.text('notes.pdf'), findsOneWidget);
      await h.close(tester);
    });

    // What readClipboard answers for a copied picture: a PNG file the app
    // wrote and owns.
    const picture =
        r'C:\Users\me\AppData\Local\Temp\ferrybeam-paste\k3j9\'
        'image-20261212-101500.png';
    const pastedPicture = SharedPayload(paths: [picture], copies: true);

    testWidgets('a copied picture is staged, then handed over when sent, and '
        'can be saved and found like a received one', (tester) async {
      final h = await pumpApp(tester, size: const Size(1200, 2400));
      h.platform.clipboard = pastedPicture;
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await paste(tester, mac: false);
      expect(find.text('image-20261212-101500.png'), findsOneWidget);

      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      expect(h.backend.movedPaths, [picture]);
      expect(h.platform.discarded, isEmpty);
      expect(find.byKey(const ValueKey('staged-files')), findsNothing);

      // FerryBeam keeps the only copy: Save as and Show in folder.
      final sent = h.controller.openItems.whereType<FileItem>().last;
      expect(sent.localPath, picture);
      expect(sent.state, FileState.local);
      await _openEntryMenu(tester, sent.id);
      expect(_menuActions(tester), [
        'copyImage',
        'save',
        'openWith',
        'reveal',
        'delete',
        'deleteEverywhere',
      ]);
      await _chooseFromMenu(tester, 'reveal');
      expect(h.platform.revealed, [picture]);
      await h.close(tester);
    });

    testWidgets('a pasted file and a pasted picture go out together, each '
        'its own way', (tester) async {
      final h = await pumpApp(tester);
      const document = r'C:\Users\me\Desktop\notes.pdf';
      h.platform.clipboard = const SharedPayload(paths: [document]);
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await paste(tester, mac: false);
      h.platform.clipboard = pastedPicture;
      await paste(tester, mac: false);
      expect(find.byTooltip('Remove'), findsNWidgets(2));

      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      // The file is referenced where it is; the picture is handed over.
      expect(h.backend.movedPaths, [picture]);
      final paths = [
        for (final f in h.controller.items.whereType<FileItem>()) f.localPath,
      ];
      expect(paths, containsAll([document, picture]));
      expect(h.platform.discarded, isEmpty);
      await h.close(tester);
    });

    testWidgets('removing a pasted picture from the box deletes it; a pasted '
        'file stays where it is', (tester) async {
      final h = await pumpApp(tester);
      h.platform.clipboard = const SharedPayload(
        paths: [r'C:\Users\me\Desktop\notes.pdf'],
      );
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await paste(tester, mac: false);
      h.platform.clipboard = pastedPicture;
      await paste(tester, mac: false);

      await tester.tap(find.byTooltip('Remove').first);
      await tester.pump();
      expect(find.text('notes.pdf'), findsNothing);
      expect(h.platform.discarded, isEmpty);

      await tester.tap(find.byTooltip('Remove'));
      await tester.pump();
      expect(find.byTooltip('Remove'), findsNothing);
      expect(h.platform.discarded, [
        [picture],
      ]);
      expect(h.backend.movedPaths, isEmpty);
      await h.close(tester);
    });

    testWidgets('a picture left in the box is deleted when another '
        'conversation opens', (tester) async {
      final h = await pumpApp(tester);
      h.platform.clipboard = pastedPicture;
      await tester.tap(find.byType(TextField));
      await tester.pump();
      await paste(tester, mac: false);
      expect(find.text('image-20261212-101500.png'), findsOneWidget);

      await h.open(tester, _phone);
      expect(find.text('image-20261212-101500.png'), findsNothing);
      expect(h.platform.discarded, [
        [picture],
      ]);
      await h.close(tester);
    });
  });

  group('iPhone look', () {
    testWidgets('the send-to sheet: a checkmark on the chosen device, no '
        'radio dots', (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 844),
          desktop: false,
          ios: true,
        );
        h.platform.shareController.add(const SharedPayload(text: 'hi'));
        await _sheetMoved(tester);
        final check = find.byKey(const ValueKey('target-check'));
        expect(check, findsOneWidget);
        expect(find.byKey(const ValueKey('target-dot')), findsNothing);
        expect(
          find.descendant(
            of: find.byKey(const ValueKey('target-all')),
            matching: check,
          ),
          findsOneWidget,
        );
        final laptop = find.byKey(ValueKey('target-${FakeBackend.laptopId}'));
        await tester.tap(laptop);
        await tester.pump();
        expect(check, findsOneWidget);
        expect(find.descendant(of: laptop, matching: check), findsOneWidget);
        expect(tester.getSemantics(laptop), _picked(true));
        // The names line up with the rows' dots elsewhere: the slot keeps
        // its width on rows without the checkmark.
        final all = find.byKey(const ValueKey('target-all'));
        expect(
          tester
              .getRect(
                find.descendant(of: all, matching: find.text('All Devices')),
              )
              .left,
          tester
              .getRect(
                find.descendant(of: laptop, matching: find.text('Work laptop')),
              )
              .left,
        );
        await tester.tap(find.byKey(const ValueKey('target-cancel')));
        await _sheetMoved(tester);
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('alerts, switches and choice lists look like iOS', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 1600),
          desktop: false,
          ios: true,
          open: _phone,
        );
        final text = h.controller.openItems.whereType<TextItem>().last;
        await _openEntryMenu(tester, text.id);
        await _chooseFromMenu(tester, 'deleteEverywhere');
        expect(find.byType(CupertinoAlertDialog), findsOneWidget);
        expect(find.byType(AlertDialog), findsNothing);
        await tester.tap(find.widgetWithText(CupertinoDialogAction, 'Cancel'));
        await tester.pumpAndSettle();

        // Back to the list, where the bar is.
        await tester.tap(find.byKey(const ValueKey('conversation-back')));
        await tester.pump();
        await tester.tap(find.text('Settings'));
        await tester.pump();
        await _openAdvanced(tester);
        // A checkmark on the chosen server, no radio dots.
        expect(find.byKey(const ValueKey('choice-check')), findsOneWidget);
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('a long press lifts a picture with Copy, Share, Save and the '
        'two deletes', (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      debugSafeToDecode = (_) async => true;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 2400),
          desktop: false,
          ios: true,
          open: _laptop,
        );
        final photo = _file(h, await _singlePicture(tester, h));
        final lift = find.byKey(
          ValueKey('lift-${photo.id.author}-${photo.id.seq}'),
        );
        expect(lift, findsOneWidget);
        await tester.ensureVisible(lift);
        await tester.pump();
        // Held until the picture has lifted, as a finger would.
        final press = await tester.startGesture(tester.getCenter(lift));
        await tester.pump(const Duration(milliseconds: 600));
        await tester.pumpAndSettle();
        await press.up();
        await tester.pumpAndSettle();
        expect(find.byType(CupertinoContextMenuAction), findsNWidgets(5));
        expect(_menuActions(tester), [
          'copyImage',
          'openWith',
          'save',
          'delete',
          'deleteEverywhere',
        ]);
        expect(find.text('Share'), findsOneWidget);
        expect(find.text('Save to Photos'), findsOneWidget);
        await tester.tap(find.byKey(const ValueKey('menu-openWith')));
        await tester.pumpAndSettle();
        expect(h.platform.openedWith, [photo.localPath]);
        expect(find.byType(CupertinoContextMenuAction), findsNothing);

        // The "…" beside it: the iOS action sheet with the same choices.
        await _openEntryMenu(tester, photo.id);
        expect(find.byType(CupertinoActionSheet), findsOneWidget);
        expect(_menuActions(tester), [
          'copyImage',
          'openWith',
          'save',
          'delete',
          'deleteEverywhere',
        ]);
        await _closeMenu(tester, desktop: false);
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
        debugSafeToDecode = null;
      }
    });

    testWidgets('the slow-connection rule and the theme are checkmark lists', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 2400),
          desktop: false,
          ios: true,
          tab: 2,
        );
        expect(find.byKey(const ValueKey('slow-files-menu')), findsNothing);
        await tester.tap(find.byKey(const ValueKey('slow-files-row')));
        await tester.pumpAndSettle();
        // The largest file, under the list.
        expect(
          find.textContaining('Files larger than 100 MB always wait'),
          findsOneWidget,
        );
        final never = find.byKey(const ValueKey('slow-files-never'));
        await tester.tap(never);
        await tester.pumpAndSettle();
        expect(h.controller.settings?.slowFiles, const SlowFiles.never());
        expect(
          find.descendant(
            of: never,
            matching: find.byKey(const ValueKey('choice-check')),
          ),
          findsOneWidget,
        );
        await tester.pageBack();
        await tester.pumpAndSettle();

        final theme = find.byKey(const ValueKey('theme-row'));
        await tester.ensureVisible(theme);
        await tester.tap(theme);
        await tester.pumpAndSettle();
        await tester.tap(find.byKey(const ValueKey('theme-light')));
        await tester.pumpAndSettle();
        expect(h.controller.uiPrefs.theme, ThemeChoice.light);
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('auto-download is a checkmark list, not a dropdown', (
      tester,
    ) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      try {
        final h = await pumpApp(
          tester,
          size: const Size(390, 1600),
          desktop: false,
          ios: true,
        );
        await tester.tap(find.text('Settings'));
        await tester.pump();
        expect(find.byType(PopupMenuButton<int>), findsNothing);
        await tester.tap(find.byKey(const ValueKey('auto-download-row')));
        await tester.pumpAndSettle();
        expect(find.byKey(const ValueKey('choice-check')), findsOneWidget);

        final never = find.byKey(const ValueKey('auto-download-0'));
        await tester.tap(never);
        await tester.pumpAndSettle();
        expect(h.controller.settings?.autoDownloadLimit, 0);
        expect(
          find.descendant(
            of: never,
            matching: find.byKey(const ValueKey('choice-check')),
          ),
          findsOneWidget,
        );
        await h.close(tester);
      } finally {
        debugDefaultTargetPlatformOverride = null;
      }
    });

    testWidgets('Android keeps the Material look', (tester) async {
      final h = await pumpApp(
        tester,
        size: const Size(420, 1600),
        desktop: false,
        open: _phone,
      );
      final text = h.controller.openItems.whereType<TextItem>().last;
      await _openEntryMenu(tester, text.id);
      await _chooseFromMenu(tester, 'deleteEverywhere');
      expect(find.byType(AlertDialog), findsOneWidget);
      expect(find.byType(CupertinoAlertDialog), findsNothing);
      await h.close(tester);
    });
  });

  testWidgets('phone layout uses a bottom bar and still shows routes', (
    tester,
  ) async {
    final h = await pumpApp(
      tester,
      size: const Size(420, 900),
      desktop: false,
      open: _laptop,
    );

    // In a conversation: the whole screen, and how the device is reached.
    expect(find.byType(NavigationBar), findsNothing);
    expect(
      tester
          .widget<Text>(find.byKey(const ValueKey('conversation-status')))
          .data,
      'Connected, slower',
    );
    // Drawn too: the relay's route, not just a coloured dot.
    final statusRow = find
        .ancestor(
          of: find.byKey(const ValueKey('conversation-status')),
          matching: find.byType(Row),
        )
        .first;
    final glyph = tester.widget<RouteGlyph>(
      find.descendant(of: statusRow, matching: find.byType(RouteGlyph)),
    );
    expect(glyph.connection, PeerConnection.relay);
    await tester.tap(find.byKey(const ValueKey('conversation-back')));
    await tester.pump();
    expect(find.byType(NavigationBar), findsOneWidget);

    await tester.tap(find.text('Devices'));
    await tester.pump();
    expect(find.text('Add device'), findsOneWidget);

    await h.close(tester);
  });

  group('send-to sheet', () {
    // A small phone.
    const small = Size(360, 640);

    /// [paths] as real files of [bytes] each, in a folder deleted after the
    /// test.
    List<String> files(List<String> names, {int bytes = 2048}) {
      final dir = Directory.systemTemp.createTempSync('fb-sheet-');
      addTearDown(() => dir.deleteSync(recursive: true));
      return [
        for (final name in names)
          (File(
            '${dir.path}${Platform.pathSeparator}$name',
          )..writeAsBytesSync(List.filled(bytes, 7))).path,
      ];
    }

    /// Fully on the screen.
    bool onScreen(WidgetTester tester, Finder finder) {
      final screen = tester.view.physicalSize / tester.view.devicePixelRatio;
      final rect = tester.getRect(finder);
      return rect.top >= 0 &&
          rect.left >= 0 &&
          rect.bottom <= screen.height &&
          rect.right <= screen.width;
    }

    /// Twelve more devices, 15 in all; the last one is the one used last.
    Future<String> manyDevices(WidgetTester tester, Harness h) async {
      for (var i = 1; i <= 12; i++) {
        h.backend.simulatePaired(
          name: 'Tablet $i',
          platform: DevicePlatform.android,
        );
      }
      await tester.pump();
      await tester.pump();
      expect(h.controller.others, hasLength(15));
      final far = h.controller.others.last.device.id;
      h.controller.lastTarget = Scope.withDevice(far);
      return far;
    }

    /// Fully inside the visible part of the device list.
    bool inList(WidgetTester tester, Finder finder) {
      final list = tester.getRect(find.byKey(const ValueKey('target-list')));
      final rect = tester.getRect(finder);
      return rect.top >= list.top - 0.5 && rect.bottom <= list.bottom + 0.5;
    }

    testWidgets('15 devices on a small phone: the title and the buttons stay, '
        'the list scrolls, the last choice is in view', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      for (var i = 1; i <= 12; i++) {
        h.backend.simulatePaired(
          name: i == 12
              ? 'A tablet with a really long name that does not fit'
              : 'Tablet $i',
          platform: DevicePlatform.android,
        );
      }
      await tester.pump();
      await tester.pump();
      final others = h.controller.others;
      expect(others, hasLength(15));
      final far = others.last.device.id;
      h.backend.simulatePeerState(far, PeerConnection.relay);
      await tester.pump();
      h.controller.lastTarget = Scope.withDevice(far);
      final before = h.controller.items.length;

      h.platform.shareController.add(const SharedPayload(text: 'to many'));
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      expect(onScreen(tester, find.text('Send to which device?')), isTrue);
      expect(onScreen(tester, find.text('to many')), isTrue);
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-cancel'))),
        isTrue,
      );
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-send'))),
        isTrue,
      );
      // Not taller than nine tenths of the screen.
      expect(
        tester.getRect(find.byType(BottomSheet)).top,
        greaterThanOrEqualTo(small.height * 0.1 - 0.5),
      );
      // Started on the one used last, far down: scrolled into view.
      final farRow = find.byKey(ValueKey('target-$far'));
      expect(tester.getSemantics(farRow), _picked(true));
      expect(inList(tester, farRow), isTrue);
      expect(inList(tester, find.byKey(const ValueKey('target-all'))), isFalse);
      // Its long name is cut short, but the status (cut short too in the
      // test font, where every letter is a square) does not squeeze it.
      final name = tester.getRect(
        find.descendant(
          of: farRow,
          matching: find.text(
            'A tablet with a really long name that does not fit',
          ),
        ),
      );
      expect(name.width, greaterThan(small.width * 0.35));
      expect(
        find.descendant(of: farRow, matching: find.text('Connected, slower')),
        findsOneWidget,
      );

      // The list scrolls back to the top; the header stays where it was.
      final title = tester.getRect(find.text('Send to which device?'));
      await tester.drag(
        find.byKey(const ValueKey('target-list')),
        const Offset(0, 2000),
      );
      await tester.pump(const Duration(milliseconds: 500));
      expect(tester.getRect(find.text('Send to which device?')), title);
      expect(inList(tester, find.byKey(const ValueKey('target-all'))), isTrue);
      expect(inList(tester, farRow), isFalse);

      // A tap only selects; Send sends there.
      await tester.tap(find.byKey(ValueKey('target-${FakeBackend.laptopId}')));
      await tester.pump();
      expect(h.controller.items, hasLength(before));
      expect(tester.getSemantics(farRow), _picked(false));
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);
      final sent = h.controller.items.last as TextItem;
      expect(sent.text, 'to many');
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.laptopId]);
      expect(h.controller.lastTarget, _laptop);

      await h.close(tester);
    });

    testWidgets('a phone held sideways: what is being sent scrolls with '
        'the list, the buttons stay', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        size: const Size(800, 360),
      );
      h.platform.photoPreparing = true;
      final far = await manyDevices(tester, h);
      final paths = files([
        for (var i = 1; i <= 20; i++) 'IMG_${i.toString().padLeft(4, '0')}.jpg',
      ]);

      h.platform.shareController.add(SharedPayload(paths: paths));
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      expect(find.text('Send photos as originals'), findsOneWidget);
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-cancel'))),
        isTrue,
      );
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-send'))),
        isTrue,
      );
      // Started on the one used last, far down: scrolled into view.
      final farRow = find.byKey(ValueKey('target-$far'));
      expect(tester.getSemantics(farRow), _picked(true));
      expect(inList(tester, farRow), isTrue);
      // The title went up with the list.
      expect(inList(tester, find.text('Send to which device?')), isFalse);

      // Back to the top: the title, then the rows.
      final list = find.byKey(const ValueKey('target-list'));
      await tester.drag(list, const Offset(0, 3000));
      await tester.pump(const Duration(milliseconds: 500));
      expect(inList(tester, find.text('Send to which device?')), isTrue);
      final laptop = find.byKey(ValueKey('target-${FakeBackend.laptopId}'));
      await tester.dragUntilVisible(laptop, list, const Offset(0, -40));
      await tester.pump(const Duration(milliseconds: 500));
      await tester.tap(laptop);
      await tester.pump();
      expect(tester.getSemantics(laptop), _picked(true));
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);
      expect(h.backend.movedPaths, hasLength(20));
      final sent = h.controller.items.whereType<FileItem>().last;
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.laptopId]);

      await h.close(tester);
    });

    testWidgets('one other device, sideways: the summary scrolls instead of '
        'running under the buttons', (tester) async {
      final h = await pumpApp(
        tester,
        desktop: false,
        others: 1,
        // Narrower than the wide layout, whose side rail does not take
        // large text (not this sheet's business).
        size: const Size(700, 340),
      );
      tester.platformDispatcher.textScaleFactorTestValue = 1.6;
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      h.platform.photoPreparing = true;

      h.platform.shareController.add(
        SharedPayload(
          text: List.generate(30, (i) => 'Line ${i + 1}').join('\n'),
          paths: files(['IMG_0001.jpg']),
        ),
      );
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      expect(find.text('Send to Pixel 8?'), findsOneWidget);
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-send'))),
        isTrue,
      );
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);
      expect(h.backend.movedPaths, hasLength(1));

      await h.close(tester);
    });

    testWidgets('very large text on a small phone: no overflow, a device can '
        'still be picked', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      tester.platformDispatcher.textScaleFactorTestValue = 2.0;
      addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
      h.platform.photoPreparing = true;
      final far = await manyDevices(tester, h);

      h.platform.shareController.add(
        SharedPayload(
          text: 'with large text',
          paths: files(['IMG_0001.jpg', 'IMG_0002.jpg']),
        ),
      );
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-send'))),
        isTrue,
      );
      final farRow = find.byKey(ValueKey('target-$far'));
      expect(inList(tester, farRow), isTrue);
      final list = find.byKey(const ValueKey('target-list'));
      await tester.drag(list, const Offset(0, 3000));
      await tester.pump(const Duration(milliseconds: 500));
      final phone = find.byKey(ValueKey('target-${FakeBackend.phoneId}'));
      await tester.dragUntilVisible(phone, list, const Offset(0, -40));
      await tester.pump(const Duration(milliseconds: 500));
      await tester.tap(phone);
      await tester.pump();
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);
      final sent = h.controller.items.whereType<FileItem>().last;
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.phoneId]);

      await h.close(tester);
    });

    testWidgets('a row leaves its name room in every language', (tester) async {
      for (final locale in const [
        Locale('en'),
        Locale('zh'),
        Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant'),
        Locale('ja'),
      ]) {
        final h = await pumpApp(
          tester,
          desktop: false,
          size: small,
          locale: locale,
        );
        // The longest status.
        h.backend.simulatePeerState(FakeBackend.phoneId, PeerConnection.relay);
        await tester.pump();
        h.platform.shareController.add(const SharedPayload(text: 'hi'));
        await _sheetMoved(tester);
        expect(tester.takeException(), isNull, reason: '$locale');
        for (final key in ['target-all', 'target-${FakeBackend.phoneId}']) {
          final row = find.byKey(ValueKey(key));
          final title = find
              .descendant(of: row, matching: find.byType(Text))
              .first;
          expect(
            tester.getRect(title).width,
            greaterThan(small.width * 0.35),
            reason: '$locale $key',
          );
        }
        await h.close(tester);
      }
    });

    testWidgets('20 shared photos: one line with how many and their total '
        'size, and the devices still show', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      h.platform.photoPreparing = true;
      final paths = files([
        for (var i = 1; i <= 20; i++) 'IMG_${i.toString().padLeft(4, '0')}.jpg',
      ], bytes: 100 * 1024);

      h.platform.shareController.add(SharedPayload(paths: paths));
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      // They will be converted: the total is the originals'.
      expect(find.text('20 files · Original 2.0 MB'), findsOneWidget);
      expect(find.textContaining('IMG_0001'), findsNothing);
      expect(find.text('Send photos as originals'), findsOneWidget);
      for (final key in [
        'target-all',
        'target-${FakeBackend.phoneId}',
        'target-send',
      ]) {
        expect(
          onScreen(tester, find.byKey(ValueKey(key))),
          isTrue,
          reason: key,
        );
      }
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);
      expect(h.backend.movedPaths, isEmpty);

      await h.close(tester);
    });

    testWidgets('several shared photos: the total is the originals\' until '
        '"Send photos as originals" is turned on', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      h.platform.photoPreparing = true;
      final paths = files([
        'IMG_0001.HEIC',
        'IMG_0002.jpg',
        'Screenshot.png',
      ], bytes: 1024);
      Finder inSummary(String text) => find.descendant(
        of: find.byKey(const ValueKey('target-summary')),
        matching: find.text(text),
      );

      h.platform.shareController.add(SharedPayload(paths: paths));
      await _sheetMoved(tester);
      expect(h.controller.uiPrefs.photosAsOriginals, isFalse);
      expect(inSummary('3 files · Original 3.0 KB'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('photos-as-originals-row')));
      await tester.pump();
      expect(h.controller.uiPrefs.photosAsOriginals, isTrue);
      expect(inSummary('3 files · 3.0 KB'), findsOneWidget);
      expect(find.textContaining('Original'), findsNothing);
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);

      await h.close(tester);
    });

    testWidgets('one shared file: its name and size on one line; the size '
        'stays when the name is long', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      const long =
          'a quarterly report with a name far too long for one line.pdf';
      final paths = files([long]);

      h.platform.shareController.add(SharedPayload(paths: paths));
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      expect(find.text(long), findsOneWidget);
      final size = find.text('  ·  2.0 KB');
      expect(size, findsOneWidget);
      expect(onScreen(tester, size), isTrue);
      expect(tester.getRect(find.text(long)).top, tester.getRect(size).top);
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);

      await h.close(tester);
    });

    testWidgets('a long shared text: three lines at most', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      final text = List.generate(30, (i) => 'Line ${i + 1}').join('\n');

      h.platform.shareController.add(SharedPayload(text: text));
      await _sheetMoved(tester);
      expect(tester.takeException(), isNull);
      final shown = tester.widget<Text>(find.text(text));
      expect(shown.maxLines, 3);
      expect(tester.getRect(find.text(text)).height, lessThan(4 * 14 * 1.45));
      expect(
        onScreen(tester, find.byKey(const ValueKey('target-all'))),
        isTrue,
      );
      await tester.tap(find.byKey(const ValueKey('target-cancel')));
      await _sheetMoved(tester);

      await h.close(tester);
    });

    testWidgets('closing the sheet without Send sends nothing', (tester) async {
      final h = await pumpApp(tester, desktop: false, size: small);
      final before = h.controller.items.length;
      Future<void> share() async {
        h.platform.shareController.add(const SharedPayload(text: 'not this'));
        await _sheetMoved(tester);
        expect(find.byKey(const ValueKey('target-sheet')), findsOneWidget);
      }

      // A tap above it.
      await share();
      await tester.tapAt(const Offset(180, 20));
      await _sheetMoved(tester);
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);

      // A swipe down.
      await share();
      await tester.fling(
        find.text('Send to which device?'),
        const Offset(0, 500),
        2000,
      );
      await _sheetMoved(tester);
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);

      // The system's back.
      await share();
      await tester.binding.handlePopRoute();
      await _sheetMoved(tester);
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);

      // Esc (a keyboard on a tablet or a computer).
      await share();
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await _sheetMoved(tester);
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);

      expect(h.controller.items, hasLength(before));
      expect(h.controller.lastTarget, isNull);

      await h.close(tester);
    });
  });

  group('fewer devices', () {
    testWidgets('two devices: the main screen is the conversation with the '
        'other one, nothing to choose', (tester) async {
      final h = await pumpApp(
        tester,
        others: 1,
        size: const Size(420, 900),
        desktop: false,
      );
      expect(find.byKey(const ValueKey('conversation-all')), findsNothing);
      expect(find.byKey(const ValueKey('conversation-back')), findsNothing);
      expect(find.byType(NavigationBar), findsOneWidget);
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-title')))
            .data,
        'Pixel 8',
      );
      expect(find.text('Message Pixel 8'), findsOneWidget);
      expect(find.textContaining('480 216'), findsOneWidget);

      await tester.enterText(find.byType(TextField), 'just us');
      await tester.pump();
      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      final sent = h.controller.openItems.last as TextItem;
      expect(sent.text, 'just us');
      expect(sent.toAll, isFalse);
      expect(sent.otherRecipients.map((r) => r.device), [FakeBackend.phoneId]);
      // One word under it.
      expect(
        tester
            .widget<Text>(
              find.byKey(ValueKey('delivery-${sent.id.author}-${sent.id.seq}')),
            )
            .data,
        'Delivered',
      );

      // A share is shown first, but there is nothing to choose.
      h.platform.shareController.add(const SharedPayload(text: 'shared'));
      await _sheetMoved(tester);
      expect(find.text('Send to Pixel 8?'), findsOneWidget);
      expect(find.byKey(const ValueKey('target-all')), findsNothing);
      expect(find.byKey(const ValueKey('target-list')), findsNothing);
      expect(find.text('shared'), findsOneWidget);
      await tester.tap(find.byKey(const ValueKey('target-send')));
      await _sheetMoved(tester);
      final shared = h.controller.items.last as TextItem;
      expect(shared.text, 'shared');
      expect(shared.otherRecipients.single.device, FakeBackend.phoneId);
      await h.close(tester);
    });

    testWidgets('two devices on a computer: dropped files wait in the send '
        'box for the other one', (tester) async {
      final h = await pumpApp(tester, others: 1);
      expect(find.byKey(const ValueKey('conversation-all')), findsNothing);
      h.platform.simulateHover!(true);
      await tester.pump();
      expect(find.text('Drop to add files'), findsOneWidget);
      expect(
        find.text('Then press Send to send them to Pixel 8'),
        findsOneWidget,
      );
      h.platform.simulateHover!(false);
      await tester.pump();

      final before = h.controller.items.length;
      h.platform.simulateDrop!([r'C:\tmp\notes.txt']);
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);
      expect(find.byKey(const ValueKey('staged-files')), findsOneWidget);
      expect(h.controller.items, hasLength(before));

      await tester.tap(find.byTooltip('Send'));
      await tester.pump();
      await tester.pump();
      final sent = h.controller.openItems.whereType<FileItem>().last;
      expect(sent.name, 'notes.txt');
      expect(sent.otherRecipients.single.device, FakeBackend.phoneId);
      expect(find.text('notes.txt'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('two devices, one conversation per device left: a drop on '
        'the list alone goes straight to the other one', (tester) async {
      final h = await pumpApp(tester, size: const Size(600, 900), others: 2);
      h.backend.simulateRemoved(FakeBackend.laptopId);
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(h.controller.listMode, isTrue);
      expect(h.controller.others, hasLength(1));
      expect(h.controller.openScope, isNull);

      h.platform.simulateHover!(true);
      await tester.pump();
      expect(find.text('Drop to send'), findsOneWidget);
      expect(find.text('Files will be sent to Pixel 8'), findsOneWidget);
      h.platform.simulateHover!(false);
      await tester.pump();

      h.platform.simulateDrop!([r'C:\tmp\notes.txt']);
      await tester.pump();
      await tester.pump();
      expect(find.byKey(const ValueKey('target-sheet')), findsNothing);
      final sent = h.controller.items.whereType<FileItem>().last;
      expect(sent.name, 'notes.txt');
      expect(sent.otherRecipients.single.device, FakeBackend.phoneId);
      await h.close(tester);
    });

    testWidgets('a second device added: the main screen becomes the list', (
      tester,
    ) async {
      final h = await pumpApp(tester, others: 1);
      expect(find.byKey(const ValueKey('conversation-all')), findsNothing);
      h.backend.simulatePairingRequest(
        name: 'New tablet',
        platform: DevicePlatform.android,
      );
      await tester.pump();
      await tester.pump();
      await tester.tap(find.text('Allow').last);
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 300));
      await tester.pump();
      expect(h.controller.listMode, isTrue);
      expect(find.byKey(const ValueKey('conversation-all')), findsOneWidget);
      // What was said with the phone is in its own conversation now.
      expect(
        find.byKey(const ValueKey('conversation-${FakeBackend.phoneId}')),
        findsOneWidget,
      );
      await h.close(tester);
    });

    testWidgets('no other device: the send box cannot be used and the empty '
        'page offers one "Add device"', (tester) async {
      final h = await pumpApp(
        tester,
        others: 0,
        size: const Size(420, 900),
        desktop: false,
      );
      expect(find.text('Add a second device'), findsOneWidget);
      expect(tester.widget<TextField>(find.byType(TextField)).enabled, isFalse);
      expect(find.text('Add a device to start sending'), findsOneWidget);
      expect(h.controller.targetFor(Scope.everything), isNull);
      // One button, on the empty page; the send box does not repeat it.
      expect(find.byKey(const ValueKey('composer-add-device')), findsNothing);
      expect(find.widgetWithText(FilledButton, 'Add device'), findsOneWidget);

      await tester.tap(find.widgetWithText(FilledButton, 'Add device'));
      await tester.pumpAndSettle();
      // "Add a device": this device's code and a place for the other's.
      expect(find.text('Copy pairing code'), findsOneWidget);
      expect(find.text('Add'), findsOneWidget);
      await h.close(tester);
    });

    testWidgets('one other device and one that left: still a list, so the '
        'old messages stay apart from the device that is left', (tester) async {
      final h = await pumpApp(tester, others: 2);
      h.backend.simulateRemoved(FakeBackend.laptopId);
      await tester.pump();
      await tester.pump();
      await tester.pump();
      expect(h.controller.others, hasLength(1));
      expect(h.controller.listMode, isTrue);

      final phone = find.byKey(
        const ValueKey('conversation-${FakeBackend.phoneId}'),
      );
      final laptop = find.byKey(
        const ValueKey('conversation-${FakeBackend.laptopId}'),
      );
      expect(phone, findsOneWidget);
      expect(laptop, findsOneWidget);
      expect(
        tester.getTopLeft(phone).dy,
        lessThan(tester.getTopLeft(laptop).dy),
      );
      // Greyed, with no word on screen; screen readers hear "Removed".
      expect(
        find.descendant(of: laptop, matching: find.text('Removed')),
        findsNothing,
      );
      final semantics = tester.ensureSemantics();
      expect(
        find.bySemanticsLabel(RegExp('Work laptop, Removed')),
        findsOneWidget,
      );
      semantics.dispose();

      // The conversation with the device that is left has none of the
      // messages of the one that left.
      await tester.tap(phone);
      await tester.pump();
      await tester.pump();
      expect(find.textContaining('Design review'), findsNothing);

      // The old conversation can be deleted as a whole, after a question;
      // then the main screen is the one conversation again.
      await tester.tap(laptop);
      await tester.pump();
      await tester.pump();
      final delete = find.byKey(const ValueKey('delete-conversation'));
      expect(delete, findsOneWidget);
      await tester.tap(delete);
      await tester.pumpAndSettle();
      expect(
        find.text('Delete the conversation with Work laptop?'),
        findsOneWidget,
      );
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(laptop, findsOneWidget);
      await tester.tap(delete);
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const ValueKey('delete-conversation-go')));
      await tester.pumpAndSettle();
      expect(h.controller.listMode, isFalse);
      expect(laptop, findsNothing);
      expect(find.textContaining('Design review'), findsNothing);
      await h.close(tester);
    });

    testWidgets('a device that left: its conversation is last, greyed and '
        'read-only', (tester) async {
      final h = await pumpApp(tester);
      h.backend.simulateRemoved(FakeBackend.laptopId);
      await tester.pump();
      await tester.pump();
      await tester.pump();

      // Two other devices are left: still a list, the laptop at the end.
      final ys = [
        for (final key in [
          'conversation-all',
          'conversation-${FakeBackend.phoneId}',
          'conversation-${FakeBackend.nasId}',
          'conversation-${FakeBackend.laptopId}',
        ])
          tester.getTopLeft(find.byKey(ValueKey(key))).dy,
      ];
      expect(ys, orderedEquals([...ys]..sort()));
      final semantics = tester.ensureSemantics();
      expect(
        find.bySemanticsLabel(RegExp('Work laptop, Removed')),
        findsOneWidget,
      );
      semantics.dispose();

      await tester.tap(
        find.byKey(const ValueKey('conversation-${FakeBackend.laptopId}')),
      );
      await tester.pump();
      await tester.pump();
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-title')))
            .data,
        'Work laptop',
      );
      expect(
        tester
            .widget<Text>(find.byKey(const ValueKey('conversation-status')))
            .data,
        'No longer one of your devices',
      );
      // What is here stays readable; nothing can be sent.
      expect(find.textContaining('Design review'), findsOneWidget);
      // Its file that never came can no longer come, and says so instead of
      // waiting for it.
      final dataset = h.controller.openItems.whereType<FileItem>().firstWhere(
        (f) => f.name == 'training-set.zip',
      );
      expect(dataset.state, FileState.sourceUnavailable);
      expect(
        find.text(
          'Work laptop is no longer one of your devices, so this file can’t '
          'be downloaded.',
        ),
        findsOneWidget,
      );
      expect(find.textContaining('Waiting for Work laptop'), findsNothing);
      expect(find.byKey(const ValueKey('composer-read-only')), findsOneWidget);
      expect(find.byType(TextField), findsNothing);
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('composer-read-only')),
          matching: find.textContaining(
            'Work laptop is no longer one of your devices',
          ),
        ),
        findsOneWidget,
      );
      await h.close(tester);
    });
  });
}

/// Settings page: chooses [key] from the menu of the setting [id] (`<id>-menu`).
Future<void> _pick(WidgetTester tester, String id, String key) async {
  final menu = find.byKey(ValueKey('$id-menu'));
  await tester.ensureVisible(menu);
  await tester.tap(menu);
  await tester.pumpAndSettle();
  await tester.tap(find.byKey(ValueKey('$id-$key')).last);
  await tester.pumpAndSettle();
}

/// Settings page: the "Advanced settings" row opens its own page.
Future<void> _openAdvanced(WidgetTester tester) async {
  final row = find.byKey(const ValueKey('open-advanced'));
  await tester.ensureVisible(row);
  await tester.tap(row);
  await tester.pumpAndSettle();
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

/// [finder] inside the open conversation (not the list beside it).
Finder _inChat(Finder finder) =>
    find.descendant(of: find.byType(ConversationPage), matching: finder);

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

/// Opens the "…" of a grid of pictures whose first picture is [first].
Future<void> _openGridMenu(WidgetTester tester, ItemId first) async {
  final more = find.byKey(ValueKey('more-grid-${first.author}-${first.seq}'));
  await tester.ensureVisible(more);
  await tester.pump();
  await tester.tap(more);
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 400));
}

/// A picture received on its own (not part of a batch), as the newest
/// message from [from] (the laptop unless said).
Future<ItemId> _singlePicture(
  WidgetTester tester,
  Harness h, {
  String from = FakeBackend.laptopId,
}) async {
  final id = h.backend.simulateReceivedFile(from, 'whiteboard.png', 900 * 1024);
  await tester.pump();
  await tester.pump();
  return id;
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

/// The file [id] as the controller has it now (the open conversation, or
/// the newest messages of all).
FileItem _file(Harness h, ItemId id) => [
  ...h.controller.openItems,
  ...h.controller.items,
].whereType<FileItem>().firstWhere((f) => f.id == id);

class _FixedLimit implements RelayFileLimit {
  const _FixedLimit(this.bytes);

  final int bytes;

  @override
  int? maxBytes(ServerMode server) => bytes;
}

/// The core's Bluetooth side, doing nothing.
class _IdleBleNode implements BleNode {
  @override
  Stream<FbBleCommand> attach() => const Stream<FbBleCommand>.empty();
  @override
  void detach() {}
  @override
  void adapter({required bool on}) {}
  @override
  void linkUp({
    required int link,
    required bool central,
    required int maxChunk,
  }) {}
  @override
  void linkDown({required int link}) {}
  @override
  void chunk({required int link, required Uint8List data}) {}
  @override
  void sent({required int link, required int count}) {}
}
