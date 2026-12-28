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
                Expanded(child: Text(title, style: context.text.titleLarge)),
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
  const PaperCard({super.key, required this.child, this.color});

  final Widget child;

  /// Instead of paper.
  final Color? color;

  @override
  Widget build(BuildContext context) => Material(
    color: color ?? context.fb.paper,
    borderRadius: BorderRadius.circular(FbShape.entry),
    clipBehavior: Clip.antiAlias,
    child: child,
  );
}

/// One row of a settings card: a title, an optional line under it, and
/// something on the right (a switch, a value, a chevron).
class SettingRow extends StatelessWidget {
  const SettingRow({
    super.key,
    required this.title,
    this.subtitle,
    this.subtitleMono = false,
    this.fullWidthHintOnNarrow = false,
    this.trailing,
    this.onTap,
  });

  final String title;
  final String? subtitle;
  final bool subtitleMono;

  /// Let a long explanation run underneath a wide choice menu on phones.
  final bool fullWidthHintOnNarrow;
  final Widget? trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final heading = Text(
      title,
      style: context.text.titleSmall!.copyWith(fontSize: 15),
    );
    final hint = subtitle == null
        ? null
        : Text(
            subtitle!,
            style: subtitleMono
                ? FbType.monoStyle(12.5, color: c.inkSoft)
                : context.text.bodySmall,
          );
    Widget withControl(Widget text) => Row(
      children: [
        Expanded(child: text),
        if (trailing != null) ...[const SizedBox(width: 12), trailing!],
      ],
    );
    Widget withHint(Widget label) => Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        label,
        if (hint != null) ...[const SizedBox(height: 3), hint],
      ],
    );

    final row = Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 10, 12),
      child: fullWidthHintOnNarrow && hint != null
          ? LayoutBuilder(
              builder: (_, constraints) => constraints.maxWidth < 480
                  ? withHint(withControl(heading))
                  : withControl(withHint(heading)),
            )
          : withControl(withHint(heading)),
    );
    return onTap == null
        ? row
        : InkWell(onTap: onTap, mouseCursor: fbClickCursor, child: row);
  }
}

/// A pushed page with a back button and the same readable column as
/// [PageFrame].
class SubPage extends StatelessWidget {
  const SubPage({
    super.key,
    required this.title,
    required this.children,
    this.centered = false,
  });

  final String title;
  final List<Widget> children;

  /// The column in the middle of a wide window instead of at its left edge.
  final bool centered;

  @override
  Widget build(BuildContext context) {
    final side = context.isWide ? 24.0 : 16.0;
    return Scaffold(
      appBar: AppBar(title: Text(title)),
      body: SafeArea(
        top: false,
        child: ListView(
          padding: EdgeInsets.fromLTRB(side, 8, side, 32),
          children: [
            Align(
              alignment: centered ? Alignment.topCenter : Alignment.topLeft,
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
    );
  }
}
