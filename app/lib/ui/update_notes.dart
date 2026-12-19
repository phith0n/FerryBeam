import 'package:material_ui/material_ui.dart';

import '../l10n/gen/l10n.dart';
import '../l10n/language.dart';
import '../platform/update_service.dart' show AppUpdate;
import '../theme/theme.dart';
import 'widgets/adaptive.dart';

/// The notes of [update] in the app's language, else in English; null
/// when there are none (no "What’s new" then).
String? updateNotesFor(BuildContext context, AppUpdate update) =>
    update.notesIn(shownLanguage(Localizations.localeOf(context)));

/// "What’s new": the notes of [version] as the manifest gives them, plain
/// selectable text in a scrollable dialog. Never read as Markdown, and
/// addresses in it are not links.
Future<void> showUpdateNotes(
  BuildContext context,
  String version,
  String notes,
) {
  final l = L10n.of(context);
  return showFbDialog<void>(
    context: context,
    builder: (context) => FbAlertDialog(
      key: const ValueKey('update-notes'),
      title: Text(l.updateNotesTitle(version)),
      content: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 480),
        child: SingleChildScrollView(
          child: SelectableText(
            notes,
            key: const ValueKey('update-notes-text'),
            style: context.text.bodyMedium,
          ),
        ),
      ),
      actions: [
        FbDialogAction(
          key: const ValueKey('update-notes-close'),
          label: l.close,
          onPressed: () => Navigator.of(context).pop(),
        ),
      ],
    ),
  );
}
