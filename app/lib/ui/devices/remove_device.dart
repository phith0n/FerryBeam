import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';

/// Removes [member] with visible progress: the core may take about five
/// seconds (it first tries to bring the other devices up to date). Shows
/// "Removing X…" meanwhile, then "X removed" or what went wrong.
Future<void> removeDeviceWithFeedback(
  BuildContext context,
  Member member,
) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  // The box is closed by its own route, not by "pop whatever is on top":
  // it goes to the root navigator while the page that asked may sit in a
  // nested one (a conversation's device page on a phone), and that page
  // may close itself before the removal returns (the core announces the
  // change first).
  Route<Object?>? box;
  var answered = false;
  void closeBox() {
    answered = true;
    final route = box;
    // Not built yet: it closes itself as soon as it is (below).
    if (route == null || !route.isActive) return;
    final navigator = route.navigator!;
    if (route.isCurrent) {
      navigator.pop();
    } else {
      navigator.removeRoute(route);
    }
  }

  unawaited(
    showFbDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (context) {
        box ??= ModalRoute.of(context);
        if (answered) {
          WidgetsBinding.instance.addPostFrameCallback((_) => closeBox());
        }
        return PopScope(
          canPop: false,
          child: FbAlertDialog(
            key: const ValueKey('removing'),
            content: Row(
              children: [
                const FbSpinner(),
                const SizedBox(width: 16),
                Expanded(child: Text(l.removing(member.device.name))),
              ],
            ),
          ),
        );
      },
    ),
  );
  try {
    await app.removeMember(member.device.id);
    closeBox();
    messenger.showSnackBar(
      SnackBar(content: Text(l.removedDone(member.device.name))),
    );
  } on BackendException catch (e) {
    closeBox();
    if (context.mounted) {
      showErrorSnackBar(
        context,
        e.code,
        e.message,
        fallback: l.errRemoveFailed,
      );
    }
  } catch (_) {
    closeBox();
    messenger.showSnackBar(SnackBar(content: Text(l.errRemoveFailed)));
  }
}

/// Asks before removing [member] (it stops receiving anything new, for
/// good), then removes it with [removeDeviceWithFeedback]. Returns whether
/// it was removed.
Future<bool> confirmAndRemoveDevice(BuildContext context, Member member) async {
  final l = L10n.of(context);
  final ok = await showFbDialog<bool>(
    context: context,
    builder: (context) => FbAlertDialog(
      key: const ValueKey('remove-confirm'),
      title: Text(l.removeTitle(member.device.name)),
      content: Text(l.removeBody),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context, false),
        ),
        FbDialogAction(
          label: l.remove,
          primary: true,
          destructive: true,
          onPressed: () => Navigator.pop(context, true),
        ),
      ],
    ),
  );
  if (!(ok ?? false) || !context.mounted) return false;
  await removeDeviceWithFeedback(context, member);
  return true;
}

/// Asks for a new name for this device and saves it. A name another device
/// already has gets a quiet hint (two devices of the same name are hard to
/// tell apart); it can still be saved.
Future<void> renameThisDevice(BuildContext context, Member self) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final taken = {
    for (final m in app.others) m.device.name.trim().toLowerCase(),
  };
  final controller = TextEditingController(text: self.device.name);
  final name = await showFbDialog<String>(
    context: context,
    builder: (context) => FbAlertDialog(
      key: const ValueKey('rename-dialog'),
      title: Text(l.renameTitle),
      content: Padding(
        padding: EdgeInsets.only(top: useCupertino(context) ? 12 : 0),
        child: SizedBox(
          width: 360,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              TextField(
                key: const ValueKey('rename-field'),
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
              ValueListenableBuilder<TextEditingValue>(
                valueListenable: controller,
                builder: (context, value, _) {
                  final typed = value.text.trim().toLowerCase();
                  if (typed.isEmpty || !taken.contains(typed)) {
                    return const SizedBox.shrink();
                  }
                  return Padding(
                    padding: const EdgeInsets.only(top: 8),
                    child: Text(
                      l.renameDuplicate,
                      key: const ValueKey('rename-duplicate'),
                      style: context.text.bodySmall,
                    ),
                  );
                },
              ),
            ],
          ),
        ),
      ),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context),
        ),
        FbDialogAction(
          label: l.save,
          primary: true,
          onPressed: () => Navigator.pop(context, controller.text),
        ),
      ],
    ),
  );
  // Not disposed here: the dialog's closing animation still shows it.
  if (name != null && name.trim().isNotEmpty) await app.rename(name.trim());
}
