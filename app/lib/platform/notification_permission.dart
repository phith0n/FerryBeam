import 'dart:async';

import 'package:flutter/services.dart' show PlatformException;

import '../state/app_controller.dart';
import 'app_log.dart';
import 'platform_services.dart';

/// Asks for permission to show notifications (Android 13+ and iOS; the
/// native side answers at once where none is needed or it was granted
/// before) as soon as there is another device in the circle: right after
/// the first pairing, or at launch if already paired. A device on its own
/// is never asked, so a fresh install sees no question on launch.
///
/// Asked at most once per run; after a platform error the next change of
/// the controller tries again. The dialog goes through
/// [AppController.systemDialog], so it never shows together with the
/// Bluetooth one.
class NotificationPermission {
  NotificationPermission(this._controller, this._platform);

  final AppController _controller;
  final PlatformServices _platform;

  bool _asked = false;

  /// Call once the node runs.
  void start() {
    _controller.addListener(_check);
    _check();
  }

  void _check() {
    if (_asked || !_controller.ready || _controller.others.isEmpty) return;
    _asked = true;
    unawaited(
      _controller
          .systemDialog(_platform.requestNotificationPermission)
          .then(
            (allowed) => AppLog.info(
              'notification permission: ${allowed ? 'allowed' : 'refused'}',
            ),
            onError: (Object e) {
              AppLog.warn('notification permission not asked: ${_why(e)}');
              _asked = false;
            },
          ),
    );
  }

  static String _why(Object e) => e is PlatformException
      ? '${e.code} ${e.message ?? ''}'
      : e.runtimeType.toString();
}
