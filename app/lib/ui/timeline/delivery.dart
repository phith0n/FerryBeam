import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/platform_icon.dart';

/// How far a message sent from here got, per receiving device. For pictures
/// sent together ([items] is the batch) a device counts as far as the
/// least of them got. Devices it was cancelled for (they left, or it was
/// deleted before it got there) are left out.
Map<String, DeliveryState> deliveryStates(List<TimelineItem> items) {
  int rank(DeliveryState s) => switch (s) {
    DeliveryState.expired || DeliveryState.refused => 0,
    DeliveryState.waiting => 1,
    DeliveryState.sent => 2,
    DeliveryState.delivered => 3,
    DeliveryState.cancelled => 4,
  };
  final states = <String, DeliveryState>{};
  for (final item in items) {
    for (final d in item.deliveries) {
      final seen = states[d.device];
      if (seen == null || rank(d.state) < rank(seen)) {
        states[d.device] = d.state;
      }
    }
  }
  states.removeWhere((_, s) => s == DeliveryState.cancelled);
  return states;
}

/// One device's state in a word ("Waiting for it to come online", "Sent",
/// "Delivered", "Not delivered"); the same words for a text and a file.
String deliveryWord(L10n l, DeliveryState state) => switch (state) {
  DeliveryState.waiting => l.deliveryWaiting,
  DeliveryState.sent => l.deliverySent,
  DeliveryState.delivered => l.deliveryDelivered,
  DeliveryState.expired => l.deliveryExpired,
  DeliveryState.refused => l.deliveryRefused,
  DeliveryState.cancelled => l.deliveryCancelled,
};

IconData _iconFor(DeliveryState state) => switch (state) {
  DeliveryState.waiting => Icons.schedule_rounded,
  DeliveryState.sent => Icons.check_rounded,
  DeliveryState.delivered => Icons.done_all_rounded,
  DeliveryState.expired || DeliveryState.refused => Icons.error_outline_rounded,
  DeliveryState.cancelled => Icons.block_rounded,
};

Color _colorFor(FbColors c, DeliveryState state) => switch (state) {
  DeliveryState.delivered => c.direct,
  DeliveryState.expired || DeliveryState.refused => c.danger,
  _ => c.inkFaint,
};

/// The line under a message sent from here. To one device: one word. To
/// several: "Delivered 2/3" (and how many it will not reach), and a tap
/// shows each device.
class DeliveryLine extends StatelessWidget {
  const DeliveryLine({super.key, required this.items});

  /// The message, or the pictures sent together with it.
  final List<TimelineItem> items;

  @override
  Widget build(BuildContext context) {
    final states = deliveryStates(items);
    if (states.isEmpty) return const SizedBox.shrink();
    final l = L10n.of(context);
    final c = context.fb;
    final first = items.first.id;
    final String text;
    final IconData icon;
    final Color color;
    if (states.length == 1) {
      final state = states.values.single;
      text = deliveryWord(l, state);
      icon = _iconFor(state);
      color = _colorFor(c, state);
    } else {
      final reached = states.values.where((s) => s.reached).length;
      final failed = states.values.where((s) => s.failed).length;
      text = [
        l.deliveryCount(reached, states.length),
        if (failed > 0) l.deliveryCountFailed(failed),
      ].join(' · ');
      icon = failed > 0
          ? Icons.error_outline_rounded
          : reached == states.length
          ? Icons.done_all_rounded
          : Icons.check_rounded;
      color = failed > 0
          ? c.danger
          : reached == states.length
          ? c.direct
          : c.inkFaint;
    }
    final line = Padding(
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 3),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Icon(icon, size: 14, color: color),
          const SizedBox(width: 4),
          Flexible(
            child: Text(
              text,
              key: ValueKey('delivery-${first.author}-${first.seq}'),
              style: context.text.labelSmall!.copyWith(color: c.inkSoft),
            ),
          ),
          if (states.length > 1) ...[
            const SizedBox(width: 2),
            Icon(Icons.chevron_right_rounded, size: 14, color: c.inkFaint),
          ],
        ],
      ),
    );
    return Padding(
      padding: const EdgeInsets.only(top: 2),
      child: Align(
        alignment: AlignmentDirectional.centerEnd,
        child: states.length == 1
            ? line
            : Semantics(
                button: true,
                child: InkWell(
                  key: ValueKey('delivery-open-${first.author}-${first.seq}'),
                  borderRadius: BorderRadius.circular(FbShape.control),
                  mouseCursor: fbClickCursor,
                  onTap: () => showDeliveryDetails(context, items),
                  child: line,
                ),
              ),
      ),
    );
  }
}

/// Each device the message went to and how far it got there; a file
/// another device is downloading right now shows how much it has.
Future<void> showDeliveryDetails(
  BuildContext context,
  List<TimelineItem> items,
) {
  final l = L10n.of(context);
  return showFbDialog<void>(
    context: context,
    builder: (context) => FbAlertDialog(
      key: const ValueKey('delivery-details'),
      title: Text(l.deliveryDetailsTitle),
      content: SizedBox(width: 360, child: _DeliveryRows(items: items)),
      actions: [
        FbDialogAction(
          label: l.close,
          primary: true,
          onPressed: () => Navigator.of(context).pop(),
        ),
      ],
    ),
  );
}

class _DeliveryRows extends StatelessWidget {
  const _DeliveryRows({required this.items});

  final List<TimelineItem> items;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final locale = Localizations.localeOf(context).toLanguageTag();
    final now = DateTime.now();
    final states = deliveryStates(items);
    final when = <String, DateTime>{
      for (final item in items)
        for (final d in item.deliveries) d.device: d.updatedAt,
    };
    final uploading = {
      for (final item in items)
        for (final u in app.uploadsOf(item.id)) u.peer: u,
    };
    final rows = [
      for (final r in items.first.otherRecipients)
        if (states.containsKey(r.device)) r,
    ];
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final r in rows)
          Padding(
            key: ValueKey('delivery-row-${r.device}'),
            padding: const EdgeInsets.symmetric(vertical: 8),
            // Name on its own line and the state under it, so the name
            // gets the whole width (the iPhone alert is only 270 points).
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Padding(
                  padding: const EdgeInsets.only(top: 1),
                  child: Icon(
                    switch (app.deviceOf(r.device)?.platform ?? r.platform) {
                      final p? => platformIconData(p),
                      null => Icons.devices_other_rounded,
                    },
                    size: 18,
                    color: c.inkSoft,
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        r.name.isEmpty ? l.removedDevice : r.name,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: context.text.bodyMedium,
                      ),
                      const SizedBox(height: 2),
                      Row(
                        children: [
                          Icon(
                            _iconFor(states[r.device]!),
                            size: 14,
                            color: _colorFor(c, states[r.device]!),
                          ),
                          const SizedBox(width: 4),
                          Flexible(
                            child: Text(
                              switch (uploading[r.device]) {
                                final u? => formatProgressBytes(
                                  u.bytesSent,
                                  u.total,
                                ),
                                null => [
                                  deliveryWord(l, states[r.device]!),
                                  if (states[r.device]!.reached &&
                                      when[r.device] != null)
                                    _when(l, when[r.device]!, now, locale),
                                ].join(' · '),
                              },
                              style: context.text.bodySmall!.copyWith(
                                color: c.inkSoft,
                                fontFeatures: const [
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
      ],
    );
  }

  static String _when(L10n l, DateTime at, DateTime now, String locale) {
    final sameDay =
        at.year == now.year && at.month == now.month && at.day == now.day;
    return sameDay
        ? formatClock(at, locale)
        : '${formatDay(l, at, now, locale)} ${formatClock(at, locale)}';
  }
}
