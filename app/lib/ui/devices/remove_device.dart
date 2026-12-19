import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../format.dart';
import '../scope.dart';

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
  final navigator = Navigator.of(context);
  showDialog<void>(
    context: context,
    barrierDismissible: false,
    builder: (context) => PopScope(
      canPop: false,
      child: AlertDialog(
        content: Row(
          children: [
            const SizedBox(
              width: 20,
              height: 20,
              child: CircularProgressIndicator(strokeWidth: 2),
            ),
            const SizedBox(width: 16),
            Expanded(child: Text(l.removing(member.device.name))),
          ],
        ),
      ),
    ),
  );
  try {
    await app.removeMember(member.device.id);
    navigator.pop();
    messenger.showSnackBar(
      SnackBar(content: Text(l.removedDone(member.device.name))),
    );
  } on BackendException catch (e) {
    navigator.pop();
    if (context.mounted) {
      showErrorSnackBar(
        context,
        e.code,
        e.message,
        fallback: l.errRemoveFailed,
      );
    }
  }
}
