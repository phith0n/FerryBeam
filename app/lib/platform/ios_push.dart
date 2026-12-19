import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart' show PlatformException;

import '../backend/backend.dart';
import '../state/app_controller.dart';
import 'app_log.dart';
import 'notification_permission.dart';
import 'platform_services.dart';

/// iPhone push (docs/development/app.md, "iOS background time, push and the
/// notification service extension"): registers the APNs token with the
/// core, which hands it to the server, and keeps the notification service
/// extension's keys up to date so it can show "device name: text" for a
/// pushed envelope while FerryBeam is not running.
///
/// Pushes only wake and announce; the messages themselves still arrive
/// through the normal sync when FerryBeam runs again. Notification
/// permission is asked by [NotificationPermission] as soon as there is
/// another device, so pushes can be shown before the first local
/// notification is due.
class IosPush {
  IosPush(this._controller, this._backend, this._platform)
    : _permission = NotificationPermission(_controller, _platform);

  final AppController _controller;
  final FerryBeamBackend _backend;
  final PlatformServices _platform;
  final NotificationPermission _permission;

  String? _sent;

  /// Call once the node runs.
  Future<void> start() async {
    _permission.start();
    _controller.addListener(_syncKeys);
    _syncKeys();
    final token = await _platform.apnsToken();
    if (token == null) {
      AppLog.info('no APNs token: pushes cannot reach this device');
      return;
    }
    try {
      await _backend.setPushToken(
        provider: token.provider,
        token: token.token,
        topic: token.topic,
      );
    } on BackendException catch (e) {
      // No server in use (builds with test hooks, or a custom setup): the
      // core keeps the token for when one is configured.
      AppLog.info('push token not registered: ${e.code}');
    }
  }

  /// Sends this device's id and the other devices' names whenever they
  /// change (pairing, renames, a fresh start as a new device).
  void _syncKeys() {
    final self = _controller.self;
    if (!_controller.ready || self == null) return;
    final names = {
      for (final m in _controller.others) m.device.id: m.device.name,
    };
    final state = jsonEncode([self.id, names]);
    if (state == _sent) return;
    _sent = state;
    final List<int> key;
    try {
      key = _backend.envelopeOpenKey();
    } on BackendException {
      _sent = null;
      return;
    }
    unawaited(
      _platform
          .setNotificationKeys(
            NotificationKeys(me: self.id, openKey: key, names: names),
          )
          .catchError((Object e) {
            // Try again on the next change.
            AppLog.warn('notification keys not saved: ${_why(e)}');
            _sent = null;
          }),
    );
  }

  static String _why(Object e) => e is PlatformException
      ? '${e.code} ${e.message ?? ''}'
      : e.runtimeType.toString();
}
