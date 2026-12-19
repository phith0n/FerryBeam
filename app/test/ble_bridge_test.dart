import 'dart:async';

import 'package:ferrybeam/platform/ble_bridge.dart';
import 'package:ferrybeam/src/rust/api/node.dart' show FbBleCommand;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

/// Records what the bridge hands to the core.
class _FakeNode implements BleNode {
  final commands = StreamController<FbBleCommand>();
  final calls = <String>[];
  Uint8List? lastChunk;
  int attaches = 0;
  int detaches = 0;

  @override
  Stream<FbBleCommand> attach() {
    attaches++;
    return commands.stream;
  }

  @override
  void detach() => detaches++;

  @override
  void adapter({required bool on}) => calls.add('adapter $on');

  @override
  void linkUp({
    required int link,
    required bool central,
    required int maxChunk,
  }) => calls.add('linkUp $link $central $maxChunk');

  @override
  void linkDown({required int link}) => calls.add('linkDown $link');

  @override
  void chunk({required int link, required Uint8List data}) {
    lastChunk = data;
    calls.add('chunk $link ${data.length}');
  }

  @override
  void sent({required int link, required int count}) =>
      calls.add('sent $link $count');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  const codec = StandardMethodCodec();

  late _FakeNode node;
  late List<MethodCall> native;

  void installNative() {
    messenger.setMockMethodCallHandler(bleChannel, (call) async {
      native.add(call);
      return switch (call.method) {
        'permission' => 'needed',
        'requestPermission' => 'granted',
        _ => null,
      };
    });
  }

  /// A call from the native side to Dart.
  Future<void> fromNative(String method, Map<String, Object> args) async {
    final reply = Completer<void>();
    await messenger.handlePlatformMessage(
      bleChannel.name,
      codec.encodeMethodCall(MethodCall(method, args)),
      (_) => reply.complete(),
    );
    await reply.future;
  }

  setUp(() {
    node = _FakeNode();
    native = [];
  });

  tearDown(() => messenger.setMockMethodCallHandler(bleChannel, null));

  test('permission answers come from the native side', () async {
    installNative();
    final bridge = BleBridge(node);
    expect(await bridge.permission(), BlePermission.needed);
    expect(await bridge.requestPermission(), BlePermission.granted);
    expect(native.map((c) => c.method), ['permission', 'requestPermission']);
  });

  test('core commands become channel calls, in order', () async {
    installNative();
    final bridge = BleBridge(node)..attach();
    expect(bridge.attached, isTrue);
    final data = Uint8List.fromList([1, 2, 3]);
    node.commands
      ..add(const FbBleCommand.start(scan: true))
      ..add(FbBleCommand.send(link: 7, data: data))
      ..add(const FbBleCommand.disconnect(link: 7, ban: true))
      ..add(const FbBleCommand.start(scan: false))
      ..add(const FbBleCommand.stop());
    await pumpEventQueue();
    expect(native.map((c) => c.method), [
      'reset',
      'start',
      'send',
      'disconnect',
      'start',
      'stop',
    ]);
    expect(native[1].arguments, {'scan': true});
    expect(native[2].arguments, {'link': 7, 'data': data});
    expect(native[3].arguments, {'link': 7, 'ban': true});
    expect(native[4].arguments, {'scan': false});
  });

  test('native events reach the core', () async {
    installNative();
    BleBridge(node).attach();
    await fromNative('adapter', {'on': true});
    await fromNative('linkUp', {'link': 3, 'central': false, 'maxChunk': 244});
    await fromNative('chunk', {
      'link': 3,
      'data': Uint8List.fromList([9, 8]),
    });
    await fromNative('sent', {'link': 3, 'count': 2});
    await fromNative('linkDown', {'link': 3});
    expect(node.calls, [
      'adapter true',
      'linkUp 3 false 244',
      'chunk 3 2',
      'sent 3 2',
      'linkDown 3',
    ]);
    expect(node.lastChunk, [9, 8]);
  });

  test('detach hands the native side back and resets it', () async {
    installNative();
    final bridge = BleBridge(node)..attach();
    bridge.detach();
    expect(bridge.attached, isFalse);
    expect(node.detaches, 1);
    await pumpEventQueue();
    expect(native.map((c) => c.method), ['reset', 'reset']);
    // No handler any more: events are not passed on.
    await fromNative('adapter', {'on': true});
    expect(node.calls, isEmpty);
  });

  test('a platform without the channel leaves Bluetooth off', () async {
    final bridge = BleBridge(node);
    expect(await bridge.permission(), BlePermission.unsupported);
    expect(bridge.unsupported, isTrue);
    bridge.attach();
    expect(bridge.attached, isFalse);
    expect(node.attaches, 0);
  });

  test('a channel that disappears after attach detaches quietly', () async {
    final bridge = BleBridge(node)..attach();
    node.commands.add(const FbBleCommand.start(scan: true));
    await pumpEventQueue();
    expect(bridge.unsupported, isTrue);
    expect(bridge.attached, isFalse);
    expect(node.detaches, 1);
  });
}
