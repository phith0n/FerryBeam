import 'dart:async';

import 'package:ferrybeam/platform/wifi_link_bridge.dart';
import 'package:ferrybeam/src/rust/api/node.dart' show FbWifiLinkCommand;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// Records what the bridge hands to the core.
class _FakeNode implements WifiLinkNode {
  final commands = StreamController<FbWifiLinkCommand>();
  final calls = <String>[];
  int detaches = 0;

  @override
  Stream<FbWifiLinkCommand> attach() => commands.stream;

  @override
  void detach() => detaches++;

  @override
  void able({required bool host, required bool join}) =>
      calls.add('able $host $join');

  @override
  void up({required Uint8List addr, required int scope}) =>
      calls.add('up $addr $scope');

  @override
  void down() => calls.add('down');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  const codec = StandardMethodCodec();

  late _FakeNode node;
  late List<MethodCall> native;

  void installNative({bool refuse = false}) {
    messenger.setMockMethodCallHandler(wifiLinkChannel, (call) async {
      native.add(call);
      if (refuse && call.method == 'host') {
        throw PlatformException(code: 'bad_args');
      }
      return null;
    });
  }

  /// A call from the native side to Dart.
  Future<void> fromNative(String method, [Map<String, Object>? args]) async {
    final reply = Completer<void>();
    await messenger.handlePlatformMessage(
      wifiLinkChannel.name,
      codec.encodeMethodCall(MethodCall(method, args)),
      (_) => reply.complete(),
    );
    await reply.future;
  }

  setUp(() {
    node = _FakeNode();
    native = [];
  });

  tearDown(() => messenger.setMockMethodCallHandler(wifiLinkChannel, null));

  test('core commands become channel calls, in order', () async {
    installNative();
    WifiLinkBridge(node).attach();
    node.commands
      ..add(const FbWifiLinkCommand.host(ssid: 'a', passphrase: 'pw1'))
      ..add(const FbWifiLinkCommand.stop())
      ..add(const FbWifiLinkCommand.join(ssid: 'b', passphrase: 'pw2'));
    await pumpEventQueue();
    expect(native.map((c) => c.method), ['attach', 'host', 'stop', 'join']);
    expect(native[1].arguments, {'ssid': 'a', 'passphrase': 'pw1'});
    expect(native[3].arguments, {'ssid': 'b', 'passphrase': 'pw2'});
  });

  test('native events reach the core', () async {
    installNative();
    WifiLinkBridge(node).attach();
    final addr = Uint8List(16)
      ..[0] = 0xfe
      ..[1] = 0x80;
    await fromNative('able', {'host': true, 'join': false});
    await fromNative('up', {'addr': addr, 'scope': 24});
    await fromNative('down');
    expect(node.calls, ['able true false', 'up $addr 24', 'down']);
  });

  test('a refused command is a down', () async {
    installNative(refuse: true);
    WifiLinkBridge(node).attach();
    node.commands.add(
      const FbWifiLinkCommand.host(ssid: 'a', passphrase: 'pw'),
    );
    await pumpEventQueue();
    expect(node.calls, ['down']);
  });

  test('detach hands the native side back and ends its network', () async {
    installNative();
    final bridge = WifiLinkBridge(node)..attach();
    bridge.detach();
    expect(bridge.attached, isFalse);
    expect(node.detaches, 1);
    await pumpEventQueue();
    expect(native.map((c) => c.method), ['attach', 'detach']);
    // No handler any more: events are not passed on.
    await fromNative('down');
    expect(node.calls, isEmpty);
  });

  test('a platform without the channel detaches quietly', () async {
    final bridge = WifiLinkBridge(node)..attach();
    await pumpEventQueue();
    expect(bridge.attached, isFalse);
    expect(node.detaches, 1);
    bridge.attach();
    expect(bridge.attached, isFalse);
  });
}
