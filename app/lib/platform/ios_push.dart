import 'dart:async';
import 'dart:convert';

import '../backend/backend.dart';
import '../state/app_controller.dart';
import 'platform_services.dart';

/// iPhone push (docs/ios.md, step 4): registers the APNs token with the
/// core, which hands it to the server, and keeps the notification service
/// extension's keys up to date so it can show "device name: text" for a
/// pushed envelope while FerryBeam is not running.
///
/// Pushes only wake and announce; the messages themselves still arrive
/// through the normal sync when FerryBeam runs again.
class IosPush {
  IosPush(this._controller, this._backend, this._platform);

  final AppController _controller;
  final FerryBeamBackend _backend;
  final PlatformServices _platform;

  String? _sent;
  bool _askedNotifications = false;

  /// Call once the node runs.
  Future<void> start() async {
    _controller.addListener(_syncKeys);
    _syncKeys();
    final token = await _platform.apnsToken();
    if (token == null) return;
    try {
      await _backend.setPushToken(
        provider: token.provider,
        token: token.token,
        topic: token.topic,
      );
    } on BackendException {
      // No server in use (builds with test hooks, or a custom setup): the
      // core keeps the token for when one is configured.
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
    // Notification permission is asked as soon as there is another device
    // (right after the first pairing, or at launch if already paired), so
    // pushes can be shown before the first local notification is due.
    if (names.isNotEmpty && !_askedNotifications) {
      _askedNotifications = true;
      unawaited(
        _platform.requestNotificationPermission().catchError((Object _) {
          _askedNotifications = false;
          return false;
        }),
      );
    }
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
          .catchError((Object _) {
            // Try again on the next change.
            _sent = null;
          }),
    );
  }
}
