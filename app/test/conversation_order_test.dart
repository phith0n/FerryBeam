import 'dart:async';

import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/launch_options.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/ui/timeline/conversation_list.dart';
import 'package:ferrybeam/ui/timeline/send_to.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

const _phone = FakeBackend.phoneId;
const _laptop = FakeBackend.laptopId;
const _nas = FakeBackend.nasId;

/// Gives the conversations in an order no rule of the UI would produce.
class _Backend extends FakeBackend {
  _Backend() : super(autoSimulate: false, otherDevices: 3);

  static const order = [_nas, 'all', _phone, _laptop];

  @override
  Future<List<Conversation>> conversations() async {
    int place(Conversation c) => order.indexOf(c.scope.deviceId ?? 'all');
    return (await super.conversations())
      ..sort((a, b) => place(a).compareTo(place(b)));
  }
}

void main() {
  testWidgets('the list and the send-to sheet show the backend\'s order', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(420, 900);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final backend = _Backend();
    final app = AppController(backend);
    await tester.pumpWidget(
      FerryBeamApp(
        controller: app,
        platform: NoopPlatformServices(isDesktop: true),
        options: const LaunchOptions(locale: Locale('en')),
      ),
    );
    unawaited(
      app.init(
        const NodeConfig(
          dataDir: '',
          deviceName: 'Test PC',
          platform: DevicePlatform.windows,
        ),
      ),
    );
    for (var i = 0; i < 8; i++) {
      await tester.pump();
    }

    /// The rows on screen whose key starts with [prefix], top to bottom.
    List<String> shown(String prefix) {
      final tops = {
        for (final id in _Backend.order)
          if (find.byKey(ValueKey('$prefix-$id')).evaluate().isNotEmpty)
            id: tester.getTopLeft(find.byKey(ValueKey('$prefix-$id'))).dy,
      };
      return tops.keys.toList()..sort((a, b) => tops[a]!.compareTo(tops[b]!));
    }

    expect(shown('conversation'), _Backend.order);

    unawaited(
      forwardMessages(
        tester.element(find.byType(ConversationList)),
        parts: const [SharedPayload(text: 'hi')],
        candidates: const [_laptop, _nas],
      ),
    );
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 300));
    expect(shown('target'), [_nas, 'all', _laptop]);

    await tester.pumpWidget(const SizedBox());
    app.dispose();
    await backend.shutdown();
  });
}
