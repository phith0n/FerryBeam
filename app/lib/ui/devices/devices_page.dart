import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import 'remove_device.dart';
import '../widgets/action_menu.dart';
import '../widgets/page_frame.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';
import 'add_device.dart';

class DevicesPage extends StatelessWidget {
  const DevicesPage({super.key});

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final self = app.circle?.self;
    final others = app.others;

    return PageFrame(
      title: l.navDevices,
      action: FilledButton.icon(
        onPressed: () => showAddDevice(context),
        icon: const Icon(Icons.add_rounded, size: 18),
        label: Text(l.addDevice),
      ),
      children: [
        for (final request in app.pairingRequests)
          Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: PairingRequestCard(request: request),
          ),
        SectionLabel(l.thisDevice),
        if (self != null) _SelfCard(member: self),
        const SizedBox(height: 24),
        SectionLabel(l.otherDevices(others.length)),
        if (others.isEmpty)
          PaperCard(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Text(
                l.devicesEmpty,
                style: context.text.bodyMedium!.copyWith(
                  color: context.fb.inkSoft,
                ),
              ),
            ),
          )
        else
          PaperCard(
            child: Column(
              children: [
                for (final (i, member) in others.indexed) ...[
                  if (i > 0) const Divider(indent: 56),
                  _MemberRow(member: member),
                ],
              ],
            ),
          ),
        const SizedBox(height: 16),
        Text(l.devicesFootnote, style: context.text.bodySmall),
      ],
    );
  }
}

class _SelfCard extends StatelessWidget {
  const _SelfCard({required this.member});

  final Member member;

  Future<void> _rename(BuildContext context) async {
    final l = L10n.of(context);
    final app = AppScope.read(context);
    final controller = TextEditingController(text: member.device.name);
    final name = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.renameTitle),
        content: SizedBox(
          width: 360,
          child: TextField(
            controller: controller,
            autofocus: true,
            maxLength: 40,
            decoration: InputDecoration(
              hintText: l.renameHint,
              fillColor: context.fb.fog,
              counterText: '',
            ),
            onSubmitted: (value) => Navigator.pop(context, value),
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context),
            child: Text(l.cancel),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, controller.text),
            child: Text(l.save),
          ),
        ],
      ),
    );
    if (name != null && name.trim().isNotEmpty) await app.rename(name.trim());
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final device = member.device;
    return PaperCard(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 12, 8, 14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                PlatformIcon(device.platform, size: 22, color: c.ink),
                const SizedBox(width: 14),
                Expanded(
                  child: Text(
                    device.name,
                    style: context.text.titleMedium,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                TextButton(
                  onPressed: () => _rename(context),
                  child: Text(l.rename),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(l.deviceId, style: context.text.labelSmall),
                      const SizedBox(height: 3),
                      Text(
                        _grouped(device.id),
                        style: FbType.monoStyle(12.5, color: c.inkSoft),
                      ),
                    ],
                  ),
                ),
                IconButton(
                  tooltip: l.copy,
                  onPressed: () async {
                    final messenger = ScaffoldMessenger.of(context);
                    await AppScope.platformOf(context).copyText(device.id);
                    messenger.showSnackBar(SnackBar(content: Text(l.copied)));
                  },
                  icon: const Icon(Icons.copy_rounded, size: 17),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  /// Groups the hex id in fours so two devices' ids can be compared by eye.
  static String _grouped(String id) {
    final buffer = StringBuffer();
    for (var i = 0; i < id.length; i += 4) {
      if (i > 0) buffer.write(i % 32 == 0 ? '\n' : ' ');
      buffer.write(id.substring(i, (i + 4).clamp(0, id.length)));
    }
    return buffer.toString();
  }
}

class _MemberRow extends StatelessWidget {
  const _MemberRow({required this.member});

  final Member member;

  Future<void> _remove(BuildContext context) async {
    final l = L10n.of(context);
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(l.removeTitle(member.device.name)),
        content: Text(l.removeBody),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: Text(l.cancel),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: context.fb.danger,
              foregroundColor: context.fb.paper,
            ),
            onPressed: () => Navigator.pop(context, true),
            child: Text(l.remove),
          ),
        ],
      ),
    );
    if (!(ok ?? false) || !context.mounted) return;
    await removeDeviceWithFeedback(context, member);
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final offline = member.connection == PeerConnection.offline;
    final detail = switch (member.connection) {
      PeerConnection.direct => l.routeDirectDetail,
      PeerConnection.relay => l.routeRelayDetail,
      PeerConnection.offline =>
        member.lastSeen == null
            ? l.routeOfflineDetail
            : l.lastSeen(formatAgo(l, member.lastSeen!, DateTime.now())),
    };

    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 6, 12),
      child: Row(
        children: [
          PlatformIcon(
            member.device.platform,
            size: 22,
            color: offline ? c.inkFaint : c.ink,
          ),
          const SizedBox(width: 18),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  member.device.name,
                  style: context.text.titleSmall!.copyWith(fontSize: 15),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
                const SizedBox(height: 5),
                Wrap(
                  spacing: 10,
                  runSpacing: 2,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: [
                    RouteBadge(member.connection),
                    Text(detail, style: context.text.bodySmall),
                  ],
                ),
              ],
            ),
          ),
          Builder(
            builder: (button) => IconButton(
              tooltip: l.moreActions,
              icon: const Icon(Icons.more_horiz, size: 20),
              onPressed: () => showActionMenu(
                context,
                anchor: globalRectOf(button),
                actions: [
                  MenuAction(
                    id: 'copyId',
                    icon: Icons.copy_rounded,
                    label: l.copyId,
                    run: () async {
                      final messenger = ScaffoldMessenger.of(context);
                      await AppScope.platformOf(context)
                          .copyText(member.device.id);
                      messenger.showSnackBar(SnackBar(content: Text(l.copied)));
                    },
                  ),
                  MenuAction(
                    id: 'remove',
                    icon: Icons.link_off_rounded,
                    label: l.remove,
                    color: c.danger,
                    run: () => _remove(context),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// "X wants to join": shown on the Devices page and as a dialog.
class PairingRequestCard extends StatelessWidget {
  const PairingRequestCard({super.key, required this.request});

  final PairingRequest request;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.read(context);
    return Container(
      decoration: BoxDecoration(
        color: c.paper,
        borderRadius: BorderRadius.circular(FbShape.entry),
        border: Border.all(color: c.ink, width: 1.2),
      ),
      padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
      child: Column(
        // Inside a dialog the card must not stretch to the full height.
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              PlatformIcon(request.device.platform, size: 20, color: c.ink),
              const SizedBox(width: 12),
              Expanded(
                child: Text(
                  l.pairRequestTitle(request.device.name),
                  style: context.text.titleSmall!.copyWith(fontSize: 15),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Text(l.pairRequestBody, style: context.text.bodySmall),
          const SizedBox(height: 6),
          Text(
            request.device.shortId,
            style: FbType.monoStyle(12.5, color: c.inkSoft),
          ),
          const SizedBox(height: 12),
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              OutlinedButton(
                onPressed: () => app.respondPairing(request, accept: false),
                child: Text(l.pairReject),
              ),
              const SizedBox(width: 8),
              FilledButton(
                onPressed: () => app.respondPairing(request, accept: true),
                child: Text(l.pairAccept),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
