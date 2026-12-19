import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/platform/ios_push.dart';
import 'package:ferrybeam/platform/platform_services.dart';
import 'package:ferrybeam/state/app_controller.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test(
    'the APNs token reaches the core and the extension gets the names',
    () async {
      final backend = FakeBackend(autoSimulate: false, otherDevices: 2);
      final controller = AppController(backend);
      await controller.init(
        const NodeConfig(
          dataDir: '',
          deviceName: 'iPhone',
          platform: DevicePlatform.ios,
        ),
      );
      final platform = NoopPlatformServices(isIOS: true)
        ..apns = const ApnsToken(
          token: 'ab01',
          sandbox: true,
          topic: 'app.ferrybeam.dev',
        );

      await IosPush(controller, backend, platform).start();

      expect(backend.pushToken, 'apns-sandbox:ab01');
      final keys = platform.notificationKeys.single;
      expect(keys.me, controller.self!.id);
      expect(keys.openKey, hasLength(32));
      expect(keys.names, {
        for (final m in controller.others) m.device.id: m.device.name,
      });
      expect(keys.names, hasLength(2));
      // Already paired: notification permission is asked right away.
      expect(platform.notificationPermissionRequests, 1);

      // Nothing changed: nothing is sent again.
      controller.notifyListeners();
      expect(platform.notificationKeys, hasLength(1));
      expect(platform.notificationPermissionRequests, 1);
    },
  );
}
