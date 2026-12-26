import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/ui/timeline/conversation_list.dart';
import 'package:flutter_test/flutter_test.dart';

Member _member(String id, {int? joined}) => Member(
  device: DeviceInfo(id: id, name: id, platform: DevicePlatform.android),
  connection: PeerConnection.offline,
  isSelf: false,
  joinedAt: joined == null ? null : DateTime.fromMillisecondsSinceEpoch(joined),
);

Conversation _said(Scope scope, int at) => Conversation(
  scope: scope,
  last: TextItem(
    id: ItemId('author', at),
    timestamp: DateTime.fromMillisecondsSinceEpoch(at),
    text: '',
  ),
);

void main() {
  test('the list is ordered by newest message, then by join time', () {
    final app = AppController(FakeBackend(autoSimulate: false));
    addTearDown(app.dispose);
    List<String> order(List<Conversation> conversations) {
      app.conversations = conversations;
      return [for (final c in conversationRows(app)) c.scope.deviceId ?? 'all'];
    }

    app.circle = Circle(
      members: [
        _member('a', joined: 10),
        _member('b', joined: 30),
        _member('d'),
        _member('c'),
        _member('e', joined: 20),
      ],
    );
    expect(order(const []), ['b', 'e', 'a', 'c', 'd', 'all']);
    expect(
      order([
        _said(const Scope.withDevice('a'), 1),
        _said(const Scope.withDevice('gone'), 9),
      ]),
      ['a', 'b', 'e', 'c', 'd', 'all', 'gone'],
    );
    expect(
      order([
        _said(const Scope.withDevice('a'), 1),
        _said(Scope.allDevices, 2),
        _said(const Scope.withDevice('e'), 3),
      ]),
      ['e', 'all', 'a', 'b', 'c', 'd'],
    );
  });
}
