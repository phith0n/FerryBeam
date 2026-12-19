import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/page_frame.dart';
import '../widgets/adaptive.dart';

/// "Storage" on the settings page: how much space FerryBeam's received
/// files take, and two clean-ups, each confirmed first. Nothing is ever
/// deleted on its own.
class StorageSection extends StatefulWidget {
  const StorageSection({super.key});

  @override
  State<StorageSection> createState() => _StorageSectionState();
}

class _StorageSectionState extends State<StorageSection> {
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    // Fresh numbers each time the page is opened.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) AppScope.read(context).refreshStorage();
    });
  }

  static const _month = Duration(days: 30);

  Future<void> _clear({required bool old}) async {
    final l = L10n.of(context);
    final app = AppScope.read(context);
    final messenger = ScaffoldMessenger.of(context);
    void say(String text) => messenger
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text)));

    // What it would free, for the question (the core counts; nothing is
    // deleted yet).
    final CleanupReport preview;
    try {
      preview = await app.cleanup(
        olderThan: old ? _month : null,
        exportedOnly: !old,
        dryRun: true,
      );
    } catch (_) {
      say(l.storageClearFailed);
      return;
    }
    if (!mounted) return;
    if (preview.files == 0) {
      say(l.storageNothing);
      return;
    }
    final body = [
      old ? l.storageClearOldBody : l.storageClearSavedBody,
      l.storageFrees(formatBytes(preview.bytes)),
    ].join(' ');
    final confirmed = await showFbDialog<bool>(
      context: context,
      builder: (context) => FbAlertDialog(
        key: const ValueKey('storage-confirm'),
        title: Text(old ? l.storageClearOldTitle : l.storageClearSavedTitle),
        content: Text(body),
        actions: [
          FbDialogAction(
            label: l.cancel,
            onPressed: () => Navigator.pop(context, false),
          ),
          FbDialogAction(
            label: l.storageClear,
            primary: true,
            destructive: true,
            onPressed: () => Navigator.pop(context, true),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    setState(() => _busy = true);
    try {
      final report = await app.cleanup(
        olderThan: old ? _month : null,
        exportedOnly: !old,
      );
      say(
        report.bytes > 0
            ? l.storageCleared(formatBytes(report.bytes))
            : l.storageNothing,
      );
    } catch (_) {
      say(l.storageClearFailed);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final platform = AppScope.platformOf(context);
    final desktop = platform.isDesktop;
    final usage = app.storage;

    final String headline;
    if (usage == null) {
      headline = l.storageUnknown;
    } else {
      headline = l.storageUsed(formatBytes(usage.totalBytes));
    }
    final details = [
      if (usage != null) l.storageFileCount(usage.fileCount),
      if (usage?.volumeFree case final free?)
        l.storageDeviceFree(formatBytes(free)),
    ].join(' · ');

    final buttonStyle = OutlinedButton.styleFrom(
      alignment: Alignment.centerLeft,
      minimumSize: const Size.fromHeight(40),
    );
    final enabled = usage != null && !_busy;

    return PaperCard(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 14, 16, 16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                Icon(Icons.inventory_2_outlined, size: 18, color: c.inkSoft),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(
                    headline,
                    key: const ValueKey('storage-used'),
                    style: context.text.titleSmall!.copyWith(fontSize: 15),
                  ),
                ),
                if (_busy) const FbSpinner(size: 16),
              ],
            ),
            if (details.isNotEmpty) ...[
              const SizedBox(height: 4),
              Text(details, style: context.text.bodySmall),
            ],
            const SizedBox(height: 8),
            Text(
              !desktop
                  ? l.storageExplain
                  : platform.canDragOut
                  ? l.storageExplainDesktop
                  : l.storageExplainSaveAs,
              style: context.text.bodySmall,
            ),
            const SizedBox(height: 14),
            OutlinedButton(
              key: const ValueKey('storage-clear-old'),
              style: buttonStyle,
              onPressed: enabled ? () => _clear(old: true) : null,
              child: Text(l.storageClearOld),
            ),
            const SizedBox(height: 8),
            OutlinedButton(
              key: const ValueKey('storage-clear-saved'),
              style: buttonStyle,
              onPressed: enabled ? () => _clear(old: false) : null,
              child: Text(l.storageClearSaved),
            ),
          ],
        ),
      ),
    );
  }
}
