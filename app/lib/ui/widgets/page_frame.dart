import 'package:material_ui/material_ui.dart';

import '../../theme/theme.dart';
import '../scope.dart';

/// Shared frame of the Devices and Settings pages: a title row with an
/// optional action, then a scrolling column held to a readable width.
class PageFrame extends StatelessWidget {
  const PageFrame({
    super.key,
    required this.title,
    required this.children,
    this.action,
  });

  final String title;
  final Widget? action;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final wide = context.isWide;
    final side = wide ? 24.0 : 16.0;
    return SafeArea(
      bottom: false,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: EdgeInsets.fromLTRB(side, wide ? 12 : 14, side, 8),
            child: Row(
              children: [
                Expanded(
                  child: Text(title, style: context.text.titleLarge),
                ),
                ?action,
              ],
            ),
          ),
          Expanded(
            child: ListView(
              padding: EdgeInsets.fromLTRB(side, 8, side, 32),
              children: [
                Align(
                  alignment: Alignment.topLeft,
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(maxWidth: 640),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: children,
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class SectionLabel extends StatelessWidget {
  const SectionLabel(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(left: 2, bottom: 8),
    child: Text(
      text,
      style: context.text.labelMedium!.copyWith(color: context.fb.inkSoft),
    ),
  );
}

class PaperCard extends StatelessWidget {
  const PaperCard({super.key, required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) => Material(
    color: context.fb.paper,
    borderRadius: BorderRadius.circular(FbShape.entry),
    clipBehavior: Clip.antiAlias,
    child: child,
  );
}
