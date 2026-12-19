import 'package:cupertino_ui/cupertino_ui.dart'
    show
        CupertinoActivityIndicator,
        CupertinoAlertDialog,
        CupertinoDialogAction,
        CupertinoSwitch,
        showCupertinoDialog;
import 'package:material_ui/material_ui.dart';

import '../../theme/theme.dart';

/// iPhone gets the controls iOS users know (alerts, switches, spinners,
/// checkmarks in choice lists); Android, Windows and macOS keep FerryBeam's
/// own look.
///
/// Decided by the theme's platform, not by the screen size, so tests can
/// switch it with `debugDefaultTargetPlatformOverride`. Flutter's own
/// `.adaptive` constructors also turn Cupertino on macOS, which is why
/// these helpers exist.
bool useCupertino(BuildContext context) =>
    Theme.of(context).platform == TargetPlatform.iOS;

/// One button of an [FbAlertDialog].
class FbDialogAction {
  const FbDialogAction({
    required this.label,
    required this.onPressed,
    this.primary = false,
    this.destructive = false,
    this.key,
  });

  final String label;
  final VoidCallback? onPressed;

  /// The answer the dialog suggests: a filled button, or bold on iOS.
  final bool primary;

  /// Takes something away for good: red.
  final bool destructive;
  final Key? key;
}

/// An alert: title, a sentence or two, and its answers. An iOS alert on
/// iPhone, a Material dialog elsewhere.
class FbAlertDialog extends StatelessWidget {
  const FbAlertDialog({
    super.key,
    this.title,
    this.content,
    this.actions = const [],
  });

  final Widget? title;
  final Widget? content;
  final List<FbDialogAction> actions;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    if (useCupertino(context)) {
      return CupertinoAlertDialog(
        title: title,
        // Material text fields and selectable text inside need a Material.
        content: content == null
            ? null
            : Material(type: MaterialType.transparency, child: content),
        actions: [
          for (final action in actions)
            CupertinoDialogAction(
              key: action.key,
              isDefaultAction: action.primary,
              isDestructiveAction: action.destructive,
              onPressed: action.onPressed,
              child: Text(action.label),
            ),
        ],
      );
    }
    return AlertDialog(
      title: title,
      content: content,
      actions: [
        for (final action in actions)
          if (action.primary)
            FilledButton(
              key: action.key,
              style: action.destructive
                  ? FilledButton.styleFrom(
                      backgroundColor: c.danger,
                      foregroundColor: c.paper,
                    )
                  : null,
              onPressed: action.onPressed,
              child: Text(action.label),
            )
          else
            TextButton(
              key: action.key,
              style: action.destructive
                  ? TextButton.styleFrom(foregroundColor: c.danger)
                  : null,
              onPressed: action.onPressed,
              child: Text(action.label),
            ),
      ],
    );
  }
}

/// [showDialog], or the iOS way of presenting an alert on iPhone (which
/// is not closed by a tap outside it: it has a Cancel button).
Future<T?> showFbDialog<T>({
  required BuildContext context,
  required WidgetBuilder builder,
  bool barrierDismissible = true,
}) {
  if (useCupertino(context)) {
    return showCupertinoDialog<T>(context: context, builder: builder);
  }
  return showDialog<T>(
    context: context,
    barrierDismissible: barrierDismissible,
    builder: builder,
  );
}

/// The busy indicator: the iOS spinner on iPhone, a thin ring elsewhere.
class FbSpinner extends StatelessWidget {
  const FbSpinner({super.key, this.size = 20, this.color});

  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    if (useCupertino(context)) {
      return CupertinoActivityIndicator(radius: size / 2, color: color);
    }
    return SizedBox(
      width: size,
      height: size,
      child: CircularProgressIndicator(strokeWidth: 2, color: color),
    );
  }
}

/// An on/off switch: the iOS switch on iPhone.
class FbSwitch extends StatelessWidget {
  const FbSwitch({super.key, required this.value, required this.onChanged});

  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) {
    if (useCupertino(context)) {
      return CupertinoSwitch(value: value, onChanged: onChanged);
    }
    return Switch(value: value, onChanged: onChanged);
  }
}
