import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/page_frame.dart';
import '../widgets/platform_icon.dart';
import '../widgets/route_glyph.dart';
import 'add_device.dart';
import 'device_detail.dart';
import 'remove_device.dart';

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

/// This device: its name (a tap opens its page; the pencil renames it
/// right away) and its device ID, kept in view so two devices' IDs can be
/// compared.
class _SelfCard extends StatelessWidget {
  const _SelfCard({required this.member});

  final Member member;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final device = member.device;
    return PaperCard(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          InkWell(
            key: const ValueKey('device-row-self'),
            onTap: () => DeviceDetailPage.open(context, device.id),
            mouseCursor: fbClickCursor,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 14, 12, 12),
              child: Row(
                children: [
                  PlatformIcon(device.platform, size: 22, color: c.ink),
                  const SizedBox(width: 18),
                  Expanded(
                    child: Text(
                      device.name,
                      style: context.text.titleMedium,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  // Renaming is the one thing done here often enough to
                  // skip the device's page.
                  IconButton(
                    key: const ValueKey('rename-self'),
                    tooltip: l.rename,
                    onPressed: () => renameThisDevice(context, member),
                    icon: Icon(Icons.edit_outlined, size: 18, color: c.inkSoft),
                  ),
                  Icon(Icons.chevron_right_rounded, color: c.inkFaint),
                ],
              ),
            ),
          ),
          const Divider(indent: 56),
          Padding(
            padding: const EdgeInsets.fromLTRB(56, 10, 8, 12),
            child: DeviceIdBlock(id: device.id, label: l.deviceId),
          ),
        ],
      ),
    );
  }
}

/// A device ID grouped in fours, with a copy button.
class DeviceIdBlock extends StatelessWidget {
  const DeviceIdBlock({super.key, required this.id, required this.label});

  final String id;
  final String label;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    return Row(
      children: [
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(label, style: context.text.labelSmall),
              const SizedBox(height: 3),
              LayoutBuilder(
                // Eight groups a line where they fit, four on a phone.
                builder: (context, constraints) => Text(
                  groupedDeviceId(
                    id,
                    perLine: constraints.maxWidth < 330 ? 4 : 8,
                  ),
                  style: FbType.monoStyle(12.5, color: c.inkSoft),
                ),
              ),
            ],
          ),
        ),
        IconButton(
          tooltip: l.copy,
          onPressed: () async {
            final messenger = ScaffoldMessenger.of(context);
            await AppScope.platformOf(context).copyText(id);
            messenger.showSnackBar(SnackBar(content: Text(l.copied)));
          },
          icon: const Icon(Icons.copy_rounded, size: 17),
        ),
      ],
    );
  }
}

/// Groups the hex id in fours so two devices' ids can be compared by eye.
String groupedDeviceId(String id, {int perLine = 8}) {
  final buffer = StringBuffer();
  for (var i = 0; i < id.length; i += 4) {
    if (i > 0) buffer.write(i % (4 * perLine) == 0 ? '\n' : ' ');
    buffer.write(id.substring(i, (i + 4).clamp(0, id.length)));
  }
  return buffer.toString();
}

/// One other device: name and how it is connected; a tap opens its page.
class _MemberRow extends StatelessWidget {
  const _MemberRow({required this.member});

  final Member member;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final offline = member.connection == PeerConnection.offline;
    final lastSeen = member.lastSeen;

    return InkWell(
      key: ValueKey('device-row-${member.device.id}'),
      onTap: () => DeviceDetailPage.open(context, member.device.id),
      mouseCursor: fbClickCursor,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 12, 12, 12),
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
                      if (offline && lastSeen != null)
                        Text(
                          l.lastSeen(formatAgo(l, lastSeen, DateTime.now())),
                          style: context.text.bodySmall,
                        ),
                    ],
                  ),
                ],
              ),
            ),
            Icon(Icons.chevron_right_rounded, color: c.inkFaint),
          ],
        ),
      ),
    );
  }
}

/// "X wants to join": shown on the Devices page.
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

/// The same question as a dialog over whatever is on screen: an iOS alert
/// on iPhone, the card elsewhere.
class PairingRequestDialog extends StatelessWidget {
  const PairingRequestDialog({super.key, required this.request});

  final PairingRequest request;

  @override
  Widget build(BuildContext context) {
    if (!useCupertino(context)) {
      return Dialog(
        backgroundColor: Colors.transparent,
        elevation: 0,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: PairingRequestCard(request: request),
        ),
      );
    }
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.read(context);
    return FbAlertDialog(
      title: Text(l.pairRequestTitle(request.device.name)),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          const SizedBox(height: 10),
          PlatformIcon(request.device.platform, size: 30, color: c.ink),
          const SizedBox(height: 10),
          Text(l.pairRequestBody, textAlign: TextAlign.center),
        ],
      ),
      actions: [
        FbDialogAction(
          label: l.pairReject,
          onPressed: () => app.respondPairing(request, accept: false),
        ),
        FbDialogAction(
          label: l.pairAccept,
          primary: true,
          onPressed: () => app.respondPairing(request, accept: true),
        ),
      ],
    );
  }
}
