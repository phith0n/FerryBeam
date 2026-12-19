import 'dart:async';

import 'package:flutter/services.dart';

import '../backend/rust_backend.dart';
import 'app_log.dart';
import '../src/rust/api/node.dart'
    show
        FbBleCommand,
        FbBleCommand_Disconnect,
        FbBleCommand_Send,
        FbBleCommand_Start,
        FbBleCommand_Stop,
        FbNode;

/// The native Bluetooth side (docs/architecture/bluetooth.md, "Native contract").
const bleChannel = MethodChannel('app.ferrybeam/ble');

/// The core's Bluetooth entry points (`FbNode.ble*`), behind an interface so
/// [BleBridge] can be tested without the native library.
abstract interface class BleNode {
  /// `ble_attach`: the core's commands from now on.
  Stream<FbBleCommand> attach();

  /// `ble_detach`.
  void detach();

  void adapter({required bool on});
  void linkUp({
    required int link,
    required bool central,
    required int maxChunk,
  });
  void linkDown({required int link});
  void chunk({required int link, required Uint8List data});
  void sent({required int link, required int count});
}

/// [BleNode] over the running node of a [RustBackend]; calls made while no
/// node runs are dropped.
class RustBleNode implements BleNode {
  RustBleNode(this._backend);

  final RustBackend _backend;

  FbNode? get _node => _backend.bridgeNode;

  @override
  Stream<FbBleCommand> attach() =>
      _node?.bleAttach() ?? const Stream<FbBleCommand>.empty();

  @override
  void detach() => _node?.bleDetach();

  @override
  void adapter({required bool on}) => _node?.bleAdapter(on_: on);

  @override
  void linkUp({
    required int link,
    required bool central,
    required int maxChunk,
  }) => _node?.bleLinkUp(link: link, central: central, maxChunk: maxChunk);

  @override
  void linkDown({required int link}) => _node?.bleLinkDown(link: link);

  @override
  void chunk({required int link, required Uint8List data}) =>
      _node?.bleChunk(link: link, data: data);

  @override
  void sent({required int link, required int count}) =>
      _node?.bleSent(link: link, count: count);
}

/// Answer of the native `permission` / `requestPermission`.
enum BlePermission { granted, needed, denied, unsupported }

/// Connects the core's Bluetooth commands and events to the native channel
/// [bleChannel], one to one. No protocol logic here: the core decides what to
/// send and when, the native side only moves chunks.
///
/// A platform without the channel (`MissingPluginException`) leaves
/// Bluetooth off, silently.
class BleBridge {
  BleBridge(this.node, {this.channel = bleChannel});

  final BleNode node;
  final MethodChannel channel;

  StreamSubscription<FbBleCommand>? _commands;
  bool _missing = false;

  /// Last permission answer logged (logged again only when it changes).
  BlePermission? _lastPermission;

  /// The platform has no native Bluetooth side.
  bool get unsupported => _missing;

  bool get attached => _commands != null;

  /// Asks the native side whether Bluetooth may be used. Never shows
  /// anything.
  Future<BlePermission> permission() => _permission('permission');

  /// Shows the system's permission dialog where there is one (Android).
  Future<BlePermission> requestPermission() => _permission('requestPermission');

  Future<BlePermission> _permission(String method) async {
    if (_missing) return BlePermission.unsupported;
    try {
      final answer = await channel.invokeMethod<String>(method);
      final permission =
          BlePermission.values.asNameMap()[answer] ?? BlePermission.unsupported;
      if (permission != _lastPermission) {
        _lastPermission = permission;
        AppLog.info('bluetooth permission: ${permission.name}');
      }
      return permission;
    } on MissingPluginException {
      _missing = true;
      AppLog.info('bluetooth: no native side on this platform');
      return BlePermission.unsupported;
    } on PlatformException catch (e) {
      AppLog.warn('bluetooth $method failed: ${e.code}');
      return BlePermission.unsupported;
    }
  }

  /// Hands the native side to the core (`ble_attach`). The core sends
  /// `start` when it wants Bluetooth. Does nothing when already attached or
  /// when the platform has no native side.
  void attach() {
    if (_missing || _commands != null) return;
    channel.setMethodCallHandler(_onCall);
    // Whatever the native side still holds (links of a node that is gone,
    // a hot restart) is unknown to this node: start from nothing.
    _invoke('reset');
    _commands = node.attach().listen(_onCommand);
    AppLog.info('bluetooth handed to the core');
  }

  /// Takes the native side away from the core (`ble_detach`), stops
  /// advertising and scanning and drops every link. Call before the node
  /// shuts down.
  void detach() {
    final commands = _commands;
    if (commands == null) return;
    _commands = null;
    channel.setMethodCallHandler(null);
    node.detach();
    AppLog.info('bluetooth taken from the core');
    // Not awaited: the bridge stream closes by itself once the core lets go
    // of the driver (see RustBackend.shutdown).
    unawaited(commands.cancel());
    if (!_missing) _invoke('reset');
  }

  void _onCommand(FbBleCommand command) {
    switch (command) {
      case FbBleCommand_Start(:final scan):
        _invoke('start', {'scan': scan});
      case FbBleCommand_Stop():
        _invoke('stop');
      case FbBleCommand_Send(:final link, :final data):
        _invoke('send', {'link': link, 'data': data});
      case FbBleCommand_Disconnect(:final link, :final ban):
        _invoke('disconnect', {'link': link, 'ban': ban});
    }
  }

  /// Not awaited: platform messages are delivered in the order sent, and
  /// the native side reports results as events.
  void _invoke(String method, [Map<String, Object>? args]) {
    channel
        .invokeMethod<void>(method, args)
        .then<void>(
          (_) {},
          onError: (Object e) {
            if (e is MissingPluginException) {
              _missing = true;
              detach();
            } else if (e is PlatformException) {
              // Refuses one command; the core recovers through its own
              // timeouts. (Identical warnings are logged once an hour.)
              AppLog.warn('bluetooth $method refused: ${e.code}');
            }
          },
        );
  }

  Future<Object?> _onCall(MethodCall call) async {
    final args = call.arguments as Map<Object?, Object?>;
    switch (call.method) {
      case 'chunk':
        node.chunk(
          link: args['link']! as int,
          data: args['data']! as Uint8List,
        );
      case 'sent':
        node.sent(link: args['link']! as int, count: args['count']! as int);
      case 'linkUp':
        node.linkUp(
          link: args['link']! as int,
          central: args['central']! as bool,
          maxChunk: args['maxChunk']! as int,
        );
      case 'linkDown':
        node.linkDown(link: args['link']! as int);
      case 'adapter':
        node.adapter(on: args['on']! as bool);
      default:
        throw MissingPluginException(call.method);
    }
    return null;
  }
}
