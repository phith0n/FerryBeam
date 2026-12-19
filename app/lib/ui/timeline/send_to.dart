import 'package:cupertino_ui/cupertino_ui.dart'
    show
        CupertinoActionSheet,
        CupertinoActionSheetAction,
        CupertinoIcons,
        showCupertinoModalPopup;
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../state/app_controller.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/platform_icon.dart';

/// Above the composer when there are at least two other devices: which of
/// them files sent from here go to ("Files go to: All devices"). The ones
/// chosen download the files on their own; the others list them and
/// download them when asked. Text always goes to every device.
class SendToChip extends StatelessWidget {
  const SendToChip({super.key});

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    if (app.others.length < 2) return const SizedBox.shrink();
    final l = L10n.of(context);
    final c = context.fb;
    final chosen = app.sendToNow;
    return Align(
      alignment: AlignmentDirectional.centerStart,
      child: TextButton.icon(
        key: const ValueKey('send-to'),
        onPressed: () => showSendToPicker(context),
        style: TextButton.styleFrom(
          foregroundColor: chosen.isEmpty ? c.inkSoft : c.ink,
          padding: const EdgeInsets.symmetric(horizontal: 8),
          minimumSize: const Size(0, 30),
          tapTargetSize: MaterialTapTargetSize.shrinkWrap,
          textStyle: context.text.labelMedium,
        ),
        icon: const Icon(Icons.devices_rounded, size: 16),
        label: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Flexible(
              child: Text(
                l.sendToLabel(sendToSummary(l, app, chosen)),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            const SizedBox(width: 2),
            const Icon(Icons.expand_more_rounded, size: 16),
          ],
        ),
      ),
    );
  }
}

/// "All devices", or the chosen devices' names.
String sendToSummary(L10n l, AppController app, List<String> chosen) {
  if (chosen.isEmpty) return l.sendToAll;
  return [for (final id in chosen) app.deviceOf(id)?.name ?? l.removedDevice]
      .join(l.listSeparator);
}

/// Lets the user tick the devices files go to. Ticking none, or every one,
/// means every device.
Future<void> showSendToPicker(BuildContext context) async {
  final app = AppScope.read(context);
  if (useCupertino(context)) {
    await showCupertinoModalPopup<void>(
      context: context,
      builder: (context) => _CupertinoSendTo(app: app),
    );
  } else {
    await showFbDialog<void>(
      context: context,
      builder: (context) => _SendToDialog(app: app),
    );
  }
}

class _CupertinoSendTo extends StatelessWidget {
  const _CupertinoSendTo({required this.app});

  final AppController app;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    return ListenableBuilder(
      listenable: app,
      builder: (context, _) {
        final chosen = app.sendToNow;
        Widget row(String key, String title, bool on, VoidCallback onTap) =>
            CupertinoActionSheetAction(
              key: ValueKey(key),
              onPressed: onTap,
              child: Row(
                children: [
                  const SizedBox(width: 28),
                  Expanded(child: Text(title, textAlign: TextAlign.center)),
                  SizedBox(
                    width: 28,
                    child: on
                        ? const Icon(CupertinoIcons.check_mark, size: 20)
                        : null,
                  ),
                ],
              ),
            );
        return CupertinoActionSheet(
          title: Text(l.sendToTitle),
          message: Text(l.sendToHint),
          actions: [
            row('send-to-all', l.sendToAll, chosen.isEmpty, () {
              app.sendTo = const [];
            }),
            for (final m in app.others)
              row(
                'send-to-${m.device.id}',
                m.device.name,
                chosen.contains(m.device.id),
                () => app.sendTo = _toggled(chosen, m.device.id),
              ),
          ],
          cancelButton: CupertinoActionSheetAction(
            key: const ValueKey('send-to-done'),
            isDefaultAction: true,
            onPressed: () => Navigator.pop(context),
            child: Text(l.done),
          ),
        );
      },
    );
  }
}

class _SendToDialog extends StatelessWidget {
  const _SendToDialog({required this.app});

  final AppController app;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    return ListenableBuilder(
      listenable: app,
      builder: (context, _) {
        final chosen = app.sendToNow;
        return AlertDialog(
          title: Text(l.sendToTitle),
          contentPadding: const EdgeInsets.fromLTRB(8, 12, 8, 0),
          content: SizedBox(
            width: 380,
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  CheckboxListTile(
                    key: const ValueKey('send-to-all'),
                    value: chosen.isEmpty,
                    onChanged: (_) => app.sendTo = const [],
                    title: Text(l.sendToAll),
                    controlAffinity: ListTileControlAffinity.leading,
                  ),
                  for (final m in app.others)
                    CheckboxListTile(
                      key: ValueKey('send-to-${m.device.id}'),
                      value: chosen.contains(m.device.id),
                      onChanged: (_) =>
                          app.sendTo = _toggled(chosen, m.device.id),
                      title: Text(m.device.name),
                      secondary: PlatformIcon(
                        m.device.platform,
                        size: 20,
                        color: c.inkSoft,
                      ),
                      controlAffinity: ListTileControlAffinity.leading,
                    ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
                    child: Text(
                      l.sendToHint,
                      style: context.text.bodySmall!.copyWith(color: c.inkSoft),
                    ),
                  ),
                ],
              ),
            ),
          ),
          actions: [
            TextButton(
              key: const ValueKey('send-to-done'),
              onPressed: () => Navigator.pop(context),
              child: Text(l.done),
            ),
          ],
        );
      },
    );
  }
}

List<String> _toggled(List<String> chosen, String id) => chosen.contains(id)
    ? [
        for (final d in chosen)
          if (d != id) d,
      ]
    : [...chosen, id];

/// Under a file someone sent to some devices only: who it was for.
String fileMeantFor(L10n l, AppController app, FileItem item) =>
    l.fileMeantFor(sendToSummary(l, app, item.recipients));
