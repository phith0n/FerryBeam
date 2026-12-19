import 'package:ferrybeam/l10n/gen/l10n.dart';
import 'package:ferrybeam/ui/format.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  // Flutter keeps a snackbar that has an action up until it is dismissed.
  // The error snackbar has "Details", and on a phone it would sit on the
  // composer and hold back every later notice.
  testWidgets('the error snackbar goes away on its own', (tester) async {
    late BuildContext ctx;
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: L10n.localizationsDelegates,
        supportedLocales: L10n.supportedLocales,
        home: Scaffold(
          body: Builder(
            builder: (context) {
              ctx = context;
              return const SizedBox.shrink();
            },
          ),
        ),
      ),
    );
    showErrorSnackBar(ctx, 'source_missing', 'gone');
    await tester.pumpAndSettle();
    expect(find.byType(SnackBar), findsOneWidget);
    await tester.pump(const Duration(seconds: 7));
    await tester.pumpAndSettle();
    expect(find.byType(SnackBar), findsNothing);
  });
}
