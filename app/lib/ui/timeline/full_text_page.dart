import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import 'entry_actions.dart';
import 'links.dart';

/// A long text in full, on its own page: what "Show all" under a folded
/// entry opens. Selectable, its web addresses open on a tap, and Copy (the
/// whole text) is at the top.
class FullTextPage extends StatelessWidget {
  const FullTextPage({super.key, required this.item});

  final TextItem item;

  static Future<void> open(BuildContext context, TextItem item) => Navigator.of(
    context,
  ).push(MaterialPageRoute<void>(builder: (_) => FullTextPage(item: item)));

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final side = context.isWide ? 32.0 : 16.0;
    return Scaffold(
      appBar: AppBar(
        title: Text(l.fullText),
        actions: [
          Builder(
            builder: (context) => IconButton(
              key: const ValueKey('full-text-copy'),
              tooltip: l.copy,
              icon: const Icon(Icons.copy_rounded),
              onPressed: () => copyEntryText(context, item),
            ),
          ),
        ],
      ),
      body: SafeArea(
        top: false,
        child: SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(side, 12, side, 32),
          child: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 800),
              child: SizedBox(
                width: double.infinity,
                child: LinkedText(
                  item.text,
                  key: const ValueKey('full-text'),
                  style: context.text.bodyLarge!.copyWith(
                    fontSize: 16,
                    height: 1.55,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
