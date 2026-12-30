import 'dart:async';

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

/// A rounded square with an icon in FerryBeam Plus's colour.
class _PlusTile extends StatelessWidget {
  const _PlusTile(this.icon, {this.size = 40, this.solid = false});

  final IconData icon;
  final double size;

  /// Filled with the colour itself instead of its tint.
  final bool solid;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(
        color: solid ? c.plus : c.plusSoft,
        borderRadius: BorderRadius.circular(size * 0.28),
      ),
      child: AnimatedSwitcher(
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : const Duration(milliseconds: 300),
        transitionBuilder: (child, animation) => ScaleTransition(
          scale: CurvedAnimation(
            parent: animation,
            curve: Curves.easeOutBack,
            reverseCurve: Curves.easeIn,
          ),
          child: FadeTransition(opacity: animation, child: child),
        ),
        child: Icon(
          icon,
          key: ValueKey(icon),
          size: size * 0.55,
          color: solid ? c.paper : c.plus,
        ),
      ),
    );
  }
}

/// The way in, first on the settings page: tinted while there is something
/// to turn on, an ordinary card once it is on.
class PlusCard extends StatelessWidget {
  const PlusCard({super.key});

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final status = plusStatus(context);
    final on = status != null;
    return PaperCard(
      color: on ? null : c.plusSoft,
      child: InkWell(
        key: const ValueKey('open-plus'),
        onTap: () => PlusPage.open(context),
        mouseCursor: fbClickCursor,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 16, 10, 16),
          child: Row(
            children: [
              _PlusTile(Icons.bolt_rounded, size: 44, solid: !on),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      on ? l.plusOn : plusName,
                      style: context.text.titleMedium,
                    ),
                    const SizedBox(height: 2),
                    Text(
                      status ?? l.plusCardBody,
                      style: context.text.bodyMedium!.copyWith(
                        color: c.inkSoft,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 12),
              Icon(
                Icons.chevron_right_rounded,
                color: on ? c.inkFaint : c.plus,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// FerryBeam Plus: what it gives and the way to enter an activation code,
/// or until when it is active.
class PlusPage extends StatefulWidget {
  const PlusPage({super.key});

  static Future<void> open(BuildContext context) =>
      Navigator.of(context)
          .push(MaterialPageRoute<void>(builder: (_) => const PlusPage()));

  @override
  State<PlusPage> createState() => _PlusPageState();
}

class _PlusPageState extends State<PlusPage> {
  /// A code was accepted while this page is open.
  bool _activated = false;

  /// The hero shows a check for a moment.
  bool _celebrating = false;
  Timer? _celebration;

  @override
  void dispose() {
    _celebration?.cancel();
    super.dispose();
  }

  Future<void> _enterCode() async {
    final accepted = await _askForCode(context);
    if (!accepted || !mounted) return;
    setState(() => _activated = _celebrating = true);
    _celebration?.cancel();
    _celebration = Timer(const Duration(seconds: 2), () {
      setState(() => _celebrating = false);
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final plan = app.plan;
    final status = plusStatus(context);
    final canEnterCode = PlusAccess.of(context) == PlusAccess.full;
    final cap = app.relayCapBytes;

    return SubPage(
      title: plusName,
      centered: true,
      children: [
        if (status != null) ...[
          _Hero(
            icon: _celebrating ? Icons.check_rounded : Icons.bolt_rounded,
            title: l.plusOn,
            line: status,
            note: _activated ? l.plusActivated : null,
          ),
          PaperCard(
            key: const ValueKey('plus-status'),
            child: Column(
              children: [
                _Benefit(Icons.speed_rounded, l.plusFaster, on: true),
                const Divider(indent: 70),
                _Benefit(
                  Icons.insert_drive_file_outlined,
                  plan?.relayFileCap != null && cap != null
                      ? l.plusFilesUpTo(formatRoundBytes(cap))
                      : l.plusLarger,
                  on: true,
                ),
                const Divider(indent: 70),
                _Benefit(Icons.devices_rounded, l.plusOnDevices, on: true),
              ],
            ),
          ),
          if (canEnterCode) ...[
            const SizedBox(height: 16),
            Center(
              child: TextButton(
                key: const ValueKey('plus-enter-code'),
                onPressed: _enterCode,
                child: Text(l.plusAnotherCode),
              ),
            ),
          ],
        ] else if (canEnterCode) ...[
          _Hero(
            icon: Icons.bolt_rounded,
            title: l.plusHeadline,
            line: l.plusTagline,
          ),
          PaperCard(
            child: Column(
              children: [
                _Benefit(
                  Icons.speed_rounded,
                  l.plusFaster,
                  body: l.plusFasterBody,
                ),
                const Divider(indent: 70),
                _Benefit(
                  Icons.insert_drive_file_outlined,
                  l.plusLarger,
                  body: l.plusLargerBody,
                ),
                const Divider(indent: 70),
                _Benefit(
                  Icons.devices_rounded,
                  l.plusDevices,
                  body: l.plusDevicesBody,
                ),
              ],
            ),
          ),
          const SizedBox(height: 16),
          Text(
            l.plusFreeNote,
            textAlign: TextAlign.center,
            style: context.text.bodySmall!.copyWith(color: c.inkSoft),
          ),
          const SizedBox(height: 20),
          Center(
            child: SizedBox(
              // The whole width on a phone.
              width: context.isWide ? 320 : double.infinity,
              child: FilledButton(
                key: const ValueKey('plus-enter-code'),
                style: FilledButton.styleFrom(minimumSize: const Size(0, 48)),
                onPressed: _enterCode,
                child: Text(l.plusHaveCode, textAlign: TextAlign.center),
              ),
            ),
          ),
        ],
      ],
    );
  }
}

/// The top of the page: the tile, a headline and one line, centred.
class _Hero extends StatelessWidget {
  const _Hero({
    required this.icon,
    required this.title,
    required this.line,
    this.note,
  });

  final IconData icon;
  final String title;
  final String line;

  /// Under them, right after a code was accepted.
  final String? note;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Padding(
      padding: const EdgeInsets.fromLTRB(8, 16, 8, 28),
      child: Column(
        children: [
          _PlusTile(icon, size: 72, solid: true),
          const SizedBox(height: 18),
          Text(
            title,
            textAlign: TextAlign.center,
            style: context.text.headlineSmall,
          ),
          const SizedBox(height: 6),
          Text(
            line,
            textAlign: TextAlign.center,
            style: context.text.bodyLarge!.copyWith(color: c.inkSoft),
          ),
          if (note != null) ...[
            const SizedBox(height: 12),
            Semantics(
              liveRegion: true,
              child: Text(
                note!,
                textAlign: TextAlign.center,
                style: context.text.titleSmall!.copyWith(color: c.plus),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// One thing Plus gives: with a sentence about it, or ([on]) with a check.
class _Benefit extends StatelessWidget {
  const _Benefit(this.icon, this.title, {this.body, this.on = false});

  final IconData icon;
  final String title;
  final String? body;
  final bool on;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
    child: Row(
      children: [
        _PlusTile(icon),
        const SizedBox(width: 14),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                title,
                style: context.text.titleSmall!.copyWith(fontSize: 15),
              ),
              if (body != null) ...[
                const SizedBox(height: 3),
                Text(body!, style: context.text.bodySmall),
              ],
            ],
          ),
        ),
        if (on) ...[
          const SizedBox(width: 12),
          Icon(Icons.check_rounded, size: 22, color: context.fb.plus),
        ],
      ],
    ),
  );
}

// ------------------------------------------------------------ entering a code

/// Asks for an activation code and redeems it: a bottom sheet, or a dialog
/// on a computer. Returns whether a code was accepted.
Future<bool> _askForCode(BuildContext context) async {
  final bool? accepted;
  if (AppScope.platformOf(context).isDesktop) {
    accepted = await showFbDialog<bool>(
      context: context,
      builder: (context) => const Dialog(
        constraints: BoxConstraints(maxWidth: 420),
        child: Padding(
          padding: EdgeInsets.all(24),
          child: _CodeForm(dialog: true),
        ),
      ),
    );
  } else {
    accepted = await showModalBottomSheet<bool>(
      context: context,
      useRootNavigator: true,
      useSafeArea: true,
      isScrollControlled: true,
      constraints: const BoxConstraints(maxWidth: 560),
      builder: (context) => SingleChildScrollView(
        // Above the keyboard.
        padding: EdgeInsets.fromLTRB(
          20,
          0,
          20,
          20 +
              MediaQuery.viewInsetsOf(context).bottom +
              MediaQuery.viewPaddingOf(context).bottom,
        ),
        child: const _CodeForm(dialog: false),
      ),
    );
  }
  return accepted ?? false;
}

/// The code field and its button; pops true once a code was accepted.
class _CodeForm extends StatefulWidget {
  const _CodeForm({required this.dialog});

  final bool dialog;

  @override
  State<_CodeForm> createState() => _CodeFormState();
}

class _CodeFormState extends State<_CodeForm> {
  final _code = TextEditingController();
  bool _busy = false;
  String? _error;

  /// Another code for a plan that is on. Decided when the form opens: the
  /// plan changes under it before it closes.
  late final bool _extending = AppScope.read(context).plan != null;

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
    if (error == null) {
      // Not when it is already closing: that would pop the page under it.
      if (ModalRoute.of(context)?.isCurrent ?? false) {
        Navigator.pop(context, true);
      }
      return;
    }
    setState(() {
      _busy = false;
      _error = error;
    });
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final button = FilledButton(
      key: const ValueKey('plus-activate'),
      style: widget.dialog
          ? null
          : FilledButton.styleFrom(minimumSize: const Size(0, 48)),
      onPressed: _busy || _code.text.trim().isEmpty ? null : _redeem,
      child: _busy
          ? const FbSpinner(size: 18)
          : Text(_extending ? l.plusExtend : l.plusTurnOn),
    );
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(l.plusCode, style: context.text.titleLarge),
        if (_extending) ...[
          const SizedBox(height: 6),
          Text(
            l.plusAddCode,
            style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
          ),
        ],
        const SizedBox(height: 16),
        TextField(
          key: const ValueKey('plus-code'),
          controller: _code,
          enabled: !_busy,
          autofocus: true,
          autocorrect: false,
          enableSuggestions: false,
          textCapitalization: TextCapitalization.characters,
          style: FbType.monoStyle(16, color: c.ink),
          decoration: InputDecoration(
            fillColor: c.fog,
            errorText: _error,
            errorMaxLines: 5,
          ),
          onChanged: (_) => setState(() => _error = null),
          onSubmitted: (_) => _redeem(),
        ),
        const SizedBox(height: 20),
        if (widget.dialog)
          Row(
            mainAxisAlignment: MainAxisAlignment.end,
            children: [
              TextButton(
                onPressed: () => Navigator.pop(context),
                child: Text(l.cancel),
              ),
              const SizedBox(width: 8),
              button,
            ],
          )
        else
          button,
      ],
    );
  }
}
