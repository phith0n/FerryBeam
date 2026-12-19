import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../shell.dart';
import '../widgets/page_frame.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';
import 'devices_page.dart';
import 'remove_device.dart';

/// What kind of device it is, in plain words.
String platformName(L10n l, DevicePlatform platform) => switch (platform) {
  DevicePlatform.windows => l.platformWindows,
  DevicePlatform.macos => l.platformMac,
  DevicePlatform.linux => l.platformLinux,
  DevicePlatform.android => l.platformAndroid,
  DevicePlatform.ios => l.platformIphone,
  DevicePlatform.cli => l.platformCli,
  DevicePlatform.web => l.platformWeb,
};

/// One device's own page, like a row's page in the phone's settings: what
/// it is, whether it can be reached and how well, its device ID, and what
/// can be done with it (rename this device; remove another one).
class DeviceDetailPage extends StatefulWidget {
  const DeviceDetailPage({super.key, required this.deviceId});

  final String deviceId;

  static Future<void> open(BuildContext context, String deviceId) =>
      Navigator.of(context).push(
        MaterialPageRoute<void>(
          builder: (_) => DeviceDetailPage(deviceId: deviceId),
        ),
      );

  @override
  State<DeviceDetailPage> createState() => _DeviceDetailPageState();
}

class _DeviceDetailPageState extends State<DeviceDetailPage> {
  bool _closing = false;

  /// The device as it was last seen in the list: still drawn while the
  /// page waits to close, rather than an empty page.
  Member? _last;

  /// The device left the list (removed here or elsewhere): back to it.
  ///
  /// Only once this page is on top. Removing it from here, the core says
  /// "the devices changed" before the removal returns, while the
  /// "Removing…" box (which cannot be closed) is still over this page:
  /// popping then would do nothing, or take that box away. When the box
  /// closes this page is current again, and [ModalRoute.of] (a dependency
  /// of [build]) builds it again, which brings it back here.
  void _closeSoon(ModalRoute<Object?>? route) {
    if (_closing || route == null || !route.isCurrent) return;
    _closing = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      if (route.isCurrent) {
        Navigator.of(context).maybePop();
      } else {
        // Something was opened over it in the meantime: wait for it again.
        _closing = false;
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final route = ModalRoute.of(context);
    final current = app.circle?.member(widget.deviceId);
    if (current == null) _closeSoon(route);
    if (current != null) _last = current;
    final member = current ?? _last;

    final List<Widget> children;
    if (member == null) {
      children = const [];
    } else {
      final device = member.device;
      final lastSeen = member.lastSeen;
      final offline = member.connection == PeerConnection.offline;
      children = [
        // Who it is.
        PaperCard(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 18, 16, 18),
            child: Row(
              children: [
                Container(
                  width: 52,
                  height: 52,
                  decoration: BoxDecoration(
                    color: c.fog,
                    borderRadius: BorderRadius.circular(FbShape.entry),
                  ),
                  child: PlatformIcon(device.platform, size: 28, color: c.ink),
                ),
                const SizedBox(width: 16),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        device.name,
                        key: const ValueKey('detail-name'),
                        style: context.text.titleMedium,
                      ),
                      const SizedBox(height: 3),
                      Text(
                        member.isSelf
                            ? '${platformName(l, device.platform)} · '
                                  '${l.thisDevice}'
                            : platformName(l, device.platform),
                        style: context.text.bodySmall,
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        // How it is connected (another device only).
        if (!member.isSelf) ...[
          const SizedBox(height: 24),
          SectionLabel(l.detailStatus),
          PaperCard(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      RouteBadge(member.connection),
                      const SizedBox(height: 6),
                      Text(
                        // A browser has no local network path and no
                        // Bluetooth: the Wi-Fi and Bluetooth hints don't
                        // apply to it.
                        switch (member.connection) {
                          PeerConnection.relay
                              when device.platform == DevicePlatform.web =>
                            l.routeRelayDetailWeb,
                          PeerConnection.offline
                              when device.platform == DevicePlatform.web =>
                            l.routeOfflineDetailWeb,
                          PeerConnection.direct => l.routeDirectDetail,
                          PeerConnection.relay => l.routeRelayDetail,
                          PeerConnection.bluetooth => l.routeBluetoothDetail,
                          PeerConnection.offline => l.routeOfflineDetail,
                        },
                        style: context.text.bodyMedium!.copyWith(
                          color: c.inkSoft,
                        ),
                      ),
                    ],
                  ),
                ),
                if (offline && lastSeen != null) ...[
                  const Divider(indent: 16),
                  _ValueRow(
                    title: l.detailLastSeen,
                    value: formatAgo(l, lastSeen, DateTime.now()),
                  ),
                ],
              ],
            ),
          ),
        ],
        // Another device: its conversation is one tap away.
        if (!member.isSelf) ...[
          const SizedBox(height: 24),
          PaperCard(
            child: _ActionRow(
              key: const ValueKey('detail-message'),
              label: l.sendMessage,
              onTap: () => AppShell.openConversation(
                context,
                Scope.withDevice(device.id),
              ),
            ),
          ),
        ],
        const SizedBox(height: 24),
        PaperCard(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 10, 8, 12),
            child: DeviceIdBlock(id: device.id, label: l.deviceId),
          ),
        ),
        const SizedBox(height: 24),
        PaperCard(
          child: member.isSelf
              ? _ActionRow(
                  key: const ValueKey('detail-rename'),
                  label: l.rename,
                  onTap: () => renameThisDevice(context, member),
                )
              : _ActionRow(
                  key: const ValueKey('detail-remove'),
                  label: l.removeDevice,
                  color: c.danger,
                  onTap: () => confirmAndRemoveDevice(context, member),
                ),
        ),
      ];
    }

    return SubPage(title: member?.device.name ?? '', children: children);
  }
}

class _ValueRow extends StatelessWidget {
  const _ValueRow({required this.title, required this.value});

  final String title;
  final String value;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
    child: Row(
      children: [
        Expanded(child: Text(title, style: context.text.bodyMedium)),
        Text(
          value,
          style: context.text.bodyMedium!.copyWith(color: context.fb.inkSoft),
        ),
      ],
    ),
  );
}

/// A tappable row that does one thing, centred like iOS's action rows.
class _ActionRow extends StatelessWidget {
  const _ActionRow({
    super.key,
    required this.label,
    required this.onTap,
    this.color,
  });

  final String label;
  final VoidCallback onTap;
  final Color? color;

  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    mouseCursor: fbClickCursor,
    child: Padding(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
      child: Text(
        label,
        textAlign: TextAlign.center,
        style: context.text.titleSmall!.copyWith(
          fontSize: 15,
          color: color ?? context.fb.ink,
        ),
      ),
    ),
  );
}
