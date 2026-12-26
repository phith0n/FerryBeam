import 'dart:async';

import 'package:flutter/services.dart';

import '../backend/rust_backend.dart';
import '../src/rust/api/node.dart'
    show
        FbNode,
        FbWifiLinkCommand,
        FbWifiLinkCommand_Host,
        FbWifiLinkCommand_Join,
        FbWifiLinkCommand_Stop;
import 'app_log.dart';

/// The native Wi-Fi link side (docs/architecture/wifi-link.md, "Native
/// contract"); Windows and Android only.
const wifiLinkChannel = MethodChannel('app.ferrybeam/wifi_link');

/// The core's Wi-Fi link entry points (`FbNode.wifiLink*`), behind an
/// interface so [WifiLinkBridge] can be tested without the native library.
abstract interface class WifiLinkNode {
  /// `wifi_link_attach`: the core's commands from now on.
  Stream<FbWifiLinkCommand> attach();

  /// `wifi_link_detach`.
  void detach();

  void able({required bool host, required bool join});

  /// [addr]: the 16 bytes of an IPv6 link-local address.
  void up({required Uint8List addr, required int scope});
  void down();
}

/// [WifiLinkNode] over the running node of a [RustBackend]; calls made while
/// no node runs are dropped.
class RustWifiLinkNode implements WifiLinkNode {
  RustWifiLinkNode(this._backend);

  final RustBackend _backend;

  FbNode? get _node => _backend.bridgeNode;

  @override
  Stream<FbWifiLinkCommand> attach() =>
      _node?.wifiLinkAttach() ?? const Stream<FbWifiLinkCommand>.empty();

  @override
  void detach() => _node?.wifiLinkDetach();

  @override
  void able({required bool host, required bool join}) =>
      _node?.wifiLinkAble(host: host, join: join);

  @override
  void up({required Uint8List addr, required int scope}) =>
      _node?.wifiLinkUp(addr: addr, scope: scope);

  @override
  void down() => _node?.wifiLinkDown();
}

/// Connects the core's Wi-Fi link commands and events to the native channel
/// [wifiLinkChannel], one to one. No decisions here: the core decides when a
/// link is made, the native side only brings the network up and down.
///
/// A platform without the channel (`MissingPluginException`) leaves the
/// feature off, silently.
class WifiLinkBridge {
  WifiLinkBridge(this.node, {this.channel = wifiLinkChannel});

  final WifiLinkNode node;
  final MethodChannel channel;

  StreamSubscription<FbWifiLinkCommand>? _commands;
  bool _missing = false;

  bool get attached => _commands != null;

  /// Hands the native side to the core (`wifi_link_attach`). The native side
  /// drops what it still holds (a node that is gone, a hot restart) and
  /// reports what this device can do.
  void attach() {
    if (_missing || _commands != null) return;
    channel.setMethodCallHandler(_onCall);
    _commands = node.attach().listen(_onCommand);
    AppLog.info('wifi link handed to the core');
    _invoke('attach');
  }

  /// Takes the native side away from the core (`wifi_link_detach`) and ends
  /// its network. Call before the node shuts down.
  void detach() {
    final commands = _commands;
    if (commands == null) return;
    _commands = null;
    channel.setMethodCallHandler(null);
    node.detach();
    AppLog.info('wifi link taken from the core');
    // Not awaited: the bridge stream closes by itself once the core lets go
    // of the driver (see RustBackend.shutdown).
    unawaited(commands.cancel());
    if (!_missing) _invoke('detach');
  }

  void _onCommand(FbWifiLinkCommand command) {
    switch (command) {
      case FbWifiLinkCommand_Host(:final ssid, :final passphrase):
        _invoke('host', {'ssid': ssid, 'passphrase': passphrase});
      case FbWifiLinkCommand_Join(:final ssid, :final passphrase):
        _invoke('join', {'ssid': ssid, 'passphrase': passphrase});
      case FbWifiLinkCommand_Stop():
        _invoke('stop');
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
              AppLog.warn('wifi link $method refused: ${e.code}');
              // A refused command starts nothing, and the core waits for an
              // answer to these two.
              if (attached && (method == 'host' || method == 'join')) {
                node.down();
              }
            }
          },
        );
  }

  Future<Object?> _onCall(MethodCall call) async {
    switch (call.method) {
      case 'able':
        final args = call.arguments as Map<Object?, Object?>;
        final host = args['host']! as bool;
        final join = args['join']! as bool;
        AppLog.info('wifi link able: host=$host join=$join');
        node.able(host: host, join: join);
      case 'up':
        final args = call.arguments as Map<Object?, Object?>;
        AppLog.info('wifi link up');
        node.up(addr: args['addr']! as Uint8List, scope: args['scope']! as int);
      case 'down':
        AppLog.info('wifi link down');
        node.down();
      default:
        throw MissingPluginException(call.method);
    }
    return null;
  }
}
