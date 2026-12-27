import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/page_frame.dart';

/// The same in every language.
const plusName = 'FerryBeam Plus';

/// How much of FerryBeam Plus this device shows.
enum PlusAccess {
  hidden,

  /// Until when it is active, without the code field.
  statusOnly,
  full;

  /// Only with the official service ([official]: connection and mailbox
  /// server are both FerryBeam's own). App Store rules do not allow unlocking
  /// features with our own codes, so iOS only shows a plan that is active.
  static PlusAccess decide({
    required bool official,
    required bool ios,
    required bool covered,
  }) {
    if (!official) return hidden;
    if (!ios) return full;
    return covered ? statusOnly : hidden;
  }

  static PlusAccess of(BuildContext context) {
    final app = AppScope.of(context);
    return decide(
      official: app.serversAreDefault,
      ios: AppScope.platformOf(context).isIOS,
      covered: app.plan != null,
    );
  }
}

/// "Active until ...", or null without a plan.
String? plusStatus(BuildContext context) {
  final plan = AppScope.of(context).plan;
  if (plan == null) return null;
  final locale = Localizations.localeOf(context).toLanguageTag();
  return L10n.of(context).plusActiveUntil(formatDate(plan.expiresAt, locale));
}

/// FerryBeam Plus: what it gives or until when it is active, and the field
/// for an activation code.
class PlusPage extends StatefulWidget {
  const PlusPage({super.key});

  static Future<void> open(BuildContext context) =>
      Navigator.of(context)
          .push(MaterialPageRoute<void>(builder: (_) => const PlusPage()));

  @override
  State<PlusPage> createState() => _PlusPageState();
}

class _PlusPageState extends State<PlusPage> {
  final _code = TextEditingController();
  bool _busy = false;
  bool _activated = false;
  String? _error;

  @override
  void dispose() {
    _code.dispose();
    super.dispose();
  }

  Future<void> _redeem() async {
    final code = _code.text.trim();
    if (_busy || code.isEmpty) return;
    final l = L10n.of(context);
    setState(() {
      _busy = true;
      _activated = false;
      _error = null;
    });
    String? error;
    try {
      await AppScope.read(context).redeemCode(code);
    } on BackendException catch (e) {
      error = e.code == 'invalid_code' ? l.plusCodeInvalid : l.plusCodeFailed;
    } catch (_) {
      error = l.plusCodeFailed;
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      _error = error;
      _activated = error == null;
      if (_activated) _code.clear();
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final status = plusStatus(context);
    final access = PlusAccess.of(context);
    return SubPage(
      title: plusName,
      children: [
        if (status != null)
          PaperCard(
            child: SettingRow(
              key: const ValueKey('plus-status'),
              title: status,
              subtitle: _activated ? l.plusActivated : null,
            ),
          )
        else if (access == PlusAccess.full)
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 2),
            child: Text(l.plusIntro, style: context.text.bodyMedium),
          ),
        if (access == PlusAccess.full) ...[
          const SizedBox(height: 24),
          SectionLabel(l.plusCode),
          TextField(
            key: const ValueKey('plus-code'),
            controller: _code,
            enabled: !_busy,
            autocorrect: false,
            enableSuggestions: false,
            textCapitalization: TextCapitalization.characters,
            style: FbType.monoStyle(13, color: c.ink),
            decoration: InputDecoration(
              helperText: status == null ? null : l.plusAddCode,
              helperMaxLines: 3,
              errorText: _error,
              errorMaxLines: 5,
            ),
            onChanged: (_) => setState(() => _error = null),
            onSubmitted: (_) => _redeem(),
          ),
          const SizedBox(height: 12),
          Align(
            alignment: Alignment.centerLeft,
            child: FilledButton(
              key: const ValueKey('plus-activate'),
              onPressed: _busy || _code.text.trim().isEmpty ? null : _redeem,
              child: _busy ? const FbSpinner(size: 18) : Text(l.plusActivate),
            ),
          ),
        ],
      ],
    );
  }
}
