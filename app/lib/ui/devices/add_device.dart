import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/qr_view.dart';
import 'scan_page.dart';

/// Opens the pairing flow: a dialog on wide windows, a full page on phones.
Future<void> showAddDevice(BuildContext context) {
  // The first time, this is when Bluetooth asks for its permission.
  AppScope.read(context).addDeviceOpened();
  if (context.isWide) {
    return showDialog<void>(
      context: context,
      builder: (context) => Dialog(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 480, maxHeight: 680),
          child: const AddDeviceView(inDialog: true),
        ),
      ),
    );
  }
  // A page like any other (back arrow, a swipe from the left edge on iOS),
  // over the whole screen whichever tab asked.
  return Navigator.of(context, rootNavigator: true).push<void>(
    MaterialPageRoute(
      builder: (context) => const AddDeviceView(inDialog: false),
    ),
  );
}

enum _Mode { invite, join }

class AddDeviceView extends StatefulWidget {
  const AddDeviceView({super.key, required this.inDialog});

  final bool inDialog;

  @override
  State<AddDeviceView> createState() => _AddDeviceViewState();
}

class _AddDeviceViewState extends State<AddDeviceView> {
  /// Where it starts: a computer shows its code, a phone opens on joining
  /// (it scans the computer's code), like signing in to a chat app's
  /// desktop version. Both can switch.
  late _Mode _mode = AppScope.platformOf(context).isDesktop
      ? _Mode.invite
      : _Mode.join;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;

    final switcher = Container(
      padding: const EdgeInsets.all(3),
      decoration: BoxDecoration(
        color: c.fog,
        borderRadius: BorderRadius.circular(FbShape.control + 3),
      ),
      child: Row(
        children: [
          for (final mode in _Mode.values)
            Expanded(
              child: _Segment(
                label: mode == _Mode.invite ? l.pairInviteTab : l.pairJoinTab,
                selected: _mode == mode,
                onTap: () => setState(() => _mode = mode),
              ),
            ),
        ],
      ),
    );

    final body = ListView(
      shrinkWrap: widget.inDialog,
      padding: const EdgeInsets.fromLTRB(20, 4, 20, 24),
      children: [
        switcher,
        const SizedBox(height: 20),
        if (_mode == _Mode.invite) const _InvitePane() else const _JoinPane(),
      ],
    );

    if (widget.inDialog) {
      return Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(20, 16, 8, 12),
            child: Row(
              children: [
                Expanded(
                  child: Text(l.addDevice, style: context.text.titleLarge),
                ),
                IconButton(
                  tooltip: l.close,
                  onPressed: () => Navigator.pop(context),
                  icon: const Icon(Icons.close_rounded),
                ),
              ],
            ),
          ),
          Flexible(child: body),
        ],
      );
    }
    return Scaffold(
      backgroundColor: c.paper,
      appBar: AppBar(backgroundColor: c.paper, title: Text(l.addDevice)),
      body: SafeArea(child: body),
    );
  }
}

class _Segment extends StatelessWidget {
  const _Segment({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Semantics(
      button: true,
      selected: selected,
      child: InkWell(
        onTap: onTap,
        mouseCursor: fbClickCursor,
        borderRadius: BorderRadius.circular(FbShape.control),
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 140),
          padding: const EdgeInsets.symmetric(vertical: 9, horizontal: 8),
          decoration: BoxDecoration(
            color: selected ? c.paper : Colors.transparent,
            borderRadius: BorderRadius.circular(FbShape.control),
            border: Border.all(color: selected ? c.line : Colors.transparent),
          ),
          alignment: Alignment.center,
          child: Text(
            label,
            textAlign: TextAlign.center,
            style: context.text.labelMedium!.copyWith(
              color: selected ? c.ink : c.inkSoft,
            ),
          ),
        ),
      ),
    );
  }
}

/// This device is already in the circle and lets a new one in.
class _InvitePane extends StatefulWidget {
  const _InvitePane();

  @override
  State<_InvitePane> createState() => _InvitePaneState();
}

class _InvitePaneState extends State<_InvitePane> {
  static const _validity = Duration(minutes: 10);

  String? _ticket;
  DateTime? _expires;
  Timer? _clock;
  Object? _error;

  /// This device had no network when the code was made: without Bluetooth
  /// nobody can reach it with the code.
  bool _noNetwork = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _create());
  }

  @override
  void dispose() {
    _clock?.cancel();
    super.dispose();
  }

  Future<void> _create() async {
    setState(() {
      _ticket = null;
      _error = null;
    });
    try {
      final platform = AppScope.platformOf(context);
      final ticket = await AppScope.read(context).createPairingTicket();
      final noNetwork = !await platform.hasNetwork();
      if (!mounted) return;
      setState(() {
        _noNetwork = noNetwork;
        _ticket = ticket;
        _expires = DateTime.now().add(_validity);
      });
      _clock?.cancel();
      _clock = Timer.periodic(const Duration(seconds: 1), (_) {
        if (mounted) setState(() {});
      });
    } catch (e) {
      if (mounted) setState(() => _error = e);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final ticket = _ticket;
    // With Bluetooth a device nearby can join without any network. Checked
    // on every build: the permission dialog of the first visit may still be
    // open when the code is made.
    final unreachable = _noNetwork && !AppScope.of(context).bluetoothAttached;

    if (_error != null) {
      return Column(
        children: [
          Text(l.pairTicketFailed, style: context.text.bodyMedium),
          const SizedBox(height: 12),
          OutlinedButton(onPressed: _create, child: Text(l.retry)),
        ],
      );
    }
    if (ticket == null) {
      return const Padding(
        padding: EdgeInsets.all(48),
        child: Center(child: FbSpinner(size: 22)),
      );
    }

    final left = _expires!.difference(DateTime.now());
    final expired = left.isNegative;
    if (expired) _clock?.cancel();
    final mm = left.inMinutes.remainder(60).toString();
    final ss = left.inSeconds.remainder(60).toString().padLeft(2, '0');

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          l.pairInviteBody,
          style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
        ),
        if (unreachable) ...[
          const SizedBox(height: 12),
          Text(
            l.pairInviteNoNetwork,
            key: const ValueKey('pair-invite-offline'),
            style: context.text.bodyMedium!.copyWith(color: c.danger),
          ),
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton(onPressed: _create, child: Text(l.pairNewCode)),
          ),
        ],
        const SizedBox(height: 20),
        Center(
          child: Opacity(
            opacity: expired ? 0.15 : 1,
            child: QrView(data: ticket, size: 216),
          ),
        ),
        const SizedBox(height: 12),
        Center(
          child: expired
              ? OutlinedButton(onPressed: _create, child: Text(l.pairNewCode))
              : Text(
                  l.pairExpiresIn('$mm:$ss'),
                  style: context.text.bodySmall!.copyWith(
                    fontFeatures: const [FontFeature.tabularFigures()],
                  ),
                ),
        ),
        const SizedBox(height: 20),
        Container(
          padding: const EdgeInsets.fromLTRB(12, 10, 6, 10),
          decoration: BoxDecoration(
            color: c.fog,
            borderRadius: BorderRadius.circular(FbShape.control),
          ),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  ticket,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: FbType.monoStyle(12, color: c.inkSoft),
                ),
              ),
              const SizedBox(width: 8),
              TextButton.icon(
                onPressed: expired
                    ? null
                    : () async {
                        final messenger = ScaffoldMessenger.of(context);
                        await AppScope.platformOf(context).copyText(ticket);
                        messenger.showSnackBar(
                          SnackBar(content: Text(l.pairTicketCopied)),
                        );
                      },
                icon: const Icon(Icons.copy_rounded, size: 16),
                label: Text(l.pairCopyTicket),
              ),
            ],
          ),
        ),
        const SizedBox(height: 12),
        Text(l.pairInviteFootnote, style: context.text.bodySmall),
      ],
    );
  }
}

/// This device leaves its own circle and joins another device's.
class _JoinPane extends StatefulWidget {
  const _JoinPane();

  @override
  State<_JoinPane> createState() => _JoinPaneState();
}

class _JoinPaneState extends State<_JoinPane> {
  final _field = TextEditingController();
  bool _joining = false;
  String? _error;

  /// Joining waits for the other device to confirm and to bring this one
  /// up to date; the core gives up after this long.
  static const _joinLimit = Duration(seconds: 60);
  DateTime? _joinStarted;
  Timer? _tick;

  @override
  void dispose() {
    _tick?.cancel();
    _field.dispose();
    super.dispose();
  }

  Future<void> _join(String ticket) async {
    final l = L10n.of(context);
    final navigator = Navigator.of(context);
    final messenger = ScaffoldMessenger.of(context);
    // Without any network and without Bluetooth there is no path to the
    // other device: say so now rather than wait out the attempt as if it
    // were asking the other side.
    final bluetooth = AppScope.read(context).bluetoothAttached;
    if (!bluetooth && !await AppScope.platformOf(context).hasNetwork()) {
      if (mounted) setState(() => _error = l.pairNoNetwork);
      return;
    }
    if (!mounted) return;
    setState(() {
      _joining = true;
      _error = null;
      _joinStarted = DateTime.now();
    });
    _tick?.cancel();
    _tick = Timer.periodic(const Duration(milliseconds: 250), (_) {
      if (mounted) setState(() {});
    });
    try {
      await AppScope.read(context).join(ticket);
      _tick?.cancel();
      if (!mounted) return;
      navigator.pop();
      messenger.showSnackBar(SnackBar(content: Text(l.pairJoined)));
    } on BackendException catch (e) {
      _tick?.cancel();
      if (!mounted) return;
      setState(() {
        _joining = false;
        _error = errorText(l, e.code);
      });
    } catch (e) {
      _tick?.cancel();
      if (!mounted) return;
      setState(() {
        _joining = false;
        _error = l.pairJoinFailed;
      });
    }
  }

  Future<void> _scan() async {
    final ticket = await Navigator.of(
      context,
    ).push<String>(MaterialPageRoute(builder: (context) => const ScanPage()));
    if (ticket != null && mounted) {
      _field.text = ticket;
      await _join(ticket);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final canScan = AppScope.platformOf(context).canScan;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          l.pairJoinBody,
          style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
        ),
        const SizedBox(height: 20),
        if (canScan) ...[
          FilledButton.icon(
            onPressed: _joining ? null : _scan,
            icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
            label: Text(l.pairScan),
          ),
          const SizedBox(height: 20),
          Text(l.pairOrPaste, style: context.text.labelMedium),
          const SizedBox(height: 8),
        ],
        TextField(
          controller: _field,
          minLines: 2,
          maxLines: 4,
          autocorrect: false,
          enableSuggestions: false,
          style: FbType.monoStyle(13, color: c.ink),
          decoration: InputDecoration(
            hintText: 'ferrybeam:pair:…',
            errorText: _error,
            errorMaxLines: 4,
            fillColor: c.fog,
          ),
          onChanged: (_) => setState(() => _error = null),
        ),
        if (_joining) ...[
          const SizedBox(height: 12),
          LinearProgressIndicator(
            key: const ValueKey('join-progress'),
            value:
                (DateTime.now().difference(_joinStarted!).inMilliseconds /
                        _joinLimit.inMilliseconds)
                    .clamp(0.0, 1.0),
          ),
          const SizedBox(height: 6),
          Text(l.pairJoinWaiting, style: context.text.bodySmall),
        ],
        const SizedBox(height: 12),
        Align(
          alignment: Alignment.centerRight,
          child: canScan
              ? OutlinedButton(
                  onPressed: _joining || _field.text.trim().isEmpty
                      ? null
                      : () => _join(_field.text),
                  child: Text(_joining ? l.pairJoining : l.pairJoin),
                )
              : FilledButton(
                  onPressed: _joining || _field.text.trim().isEmpty
                      ? null
                      : () => _join(_field.text),
                  child: Text(_joining ? l.pairJoining : l.pairJoin),
                ),
        ),
      ],
    );
  }
}
