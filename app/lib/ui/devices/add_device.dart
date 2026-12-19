import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../state/app_controller.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/qr_view.dart';
import 'scan_page.dart';

/// Opens the pairing flow: a dialog on wide windows, a full page on phones.
Future<void> showAddDevice(BuildContext context) {
  // The first time, this is when Bluetooth asks for its permission; without
  // any network it asks again, Bluetooth being the only way then.
  final app = AppScope.read(context);
  unawaited(
    AppScope.platformOf(context)
        .hasNetwork()
        .then((online) => app.addDeviceOpened(offline: !online)),
  );
  if (context.isWide) {
    return showDialog<void>(
      context: context,
      builder: (context) => Dialog(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 480, maxHeight: 720),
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

/// How much of a pairing code is put on screen: the text prefix and the
/// first characters after it, never the end. A ticket ends with its
/// one-time secret (the last `SECRET_TAIL_CHARS` = 48 characters, see
/// `crates/ferrybeam-core/src/ticket.rs`), so what is shown is not enough
/// to pair; the whole code only leaves this device through "Copy pairing
/// code" (and, in another ticket, through the QR code).
String visibleTicketPart(String ticket) {
  const prefix = 'ferrybeam:pair:';
  const hiddenTail = 48;
  const atMost = 16;
  if (!ticket.startsWith(prefix)) return '';
  final body = ticket.length - prefix.length;
  final shown = math.max(
    0,
    math.min(atMost, math.min(body ~/ 2, body - hiddenTail)),
  );
  return ticket.substring(0, prefix.length + shown);
}

/// One page for both devices of a pairing: it shows this device's codes
/// and takes the other device's code (scanned or pasted). Which of the two
/// devices joins the other is worked out by the core; nothing here asks.
///
/// The codes stop working when the page closes (also when its window is
/// hidden to the tray: then the page closes), after a pairing, or when
/// they run out. Going to the background does not void them: the text
/// code is copied to be sent from another app (a chat, mail), and must
/// still work when it is pasted on the other device. The QR code is only
/// taken off the screen while the app is away (nobody can scan it then)
/// and a new one is shown as soon as the app is back on screen.
class AddDeviceView extends StatefulWidget {
  const AddDeviceView({super.key, required this.inDialog});

  final bool inDialog;

  /// A new QR code this often. The one before stays valid for as long
  /// again (the core gives each a life of twice this).
  static const qrEvery = Duration(seconds: 30);

  /// A new text code this often: a little before the ten minutes of the
  /// one on screen are up.
  static const textEvery = Duration(minutes: 9, seconds: 30);

  @override
  State<AddDeviceView> createState() => _AddDeviceViewState();
}

class _AddDeviceViewState extends State<AddDeviceView>
    with WidgetsBindingObserver {
  late AppController _app;
  StreamSubscription<Notice>? _notices;
  StreamSubscription<TicketKind>? _spent;
  StreamSubscription<void>? _windowHidden;

  /// The app is not on screen (in the background, minimised, its window
  /// hidden or covered): no QR code is shown and none is made. The text
  /// code stays as it is.
  bool _away = false;

  // ---- this device's codes
  String? _qr;
  String? _text;
  Timer? _qrTimer;
  Timer? _textTimer;
  Object? _codeError;

  /// This device had no network when the code was made: without Bluetooth
  /// nobody can reach it with the code.
  bool _noNetwork = false;

  // ---- the other device's code
  final _field = TextEditingController();
  bool _pairing = false;
  String? _error;
  bool _closed = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      // Whichever device used the other's code: once the two are together
      // this page has done its job. (The shell says "Added ...".)
      _notices = _app.notices.listen((notice) {
        if (notice is PairedNotice) _close();
      });
      // A code on screen that was used up (or voided): show a new one.
      // (A QR code used up while the app is away is replaced on return.)
      _spent = _app.ticketSpent.listen((kind) {
        if (!mounted || _closed || _codeError != null) return;
        if (kind == TicketKind.qr && _away) return;
        unawaited(_newCode(kind));
      });
      // Hidden to the tray: nobody is looking at this page any more. The
      // lifecycle may or may not say "hidden" for that (it depends on the
      // platform and how the window was hidden), so the native side says
      // it outright, and the page simply closes: its codes go with it.
      _windowHidden = AppScope.platformOf(context).windowHidden.listen((_) {
        _leaveScreen();
        _close();
      });
      _startCodes();
      // A pairing started here before the page was closed may still be
      // under way: show it (and how it ends) rather than an idle page.
      final running = _app.pairingInProgress;
      if (running != null) unawaited(_follow(running));
    });
  }

  /// The app went off screen or came back on it.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    switch (state) {
      case AppLifecycleState.hidden:
      case AppLifecycleState.paused:
      case AppLifecycleState.detached:
        _leaveScreen();
      case AppLifecycleState.resumed:
      case AppLifecycleState.inactive:
        // On screen again. `inactive` counts too: a Mac window that was
        // covered by another one comes back as `inactive` (visible, not
        // focused), and must not wait for a click to show its QR code.
        // Another window having the focus or the notification shade being
        // down (`inactive` straight from `resumed`) changes nothing.
        if (_away && mounted && !_closed) {
          _away = false;
          if (_codeError == null) unawaited(_newQrCode());
        }
    }
  }

  /// The page is no longer on screen: its QR code is taken away and its
  /// rotation stops. Nothing is voided (the core can only void all codes
  /// at once, and the text code may be on its way to the other device in
  /// a chat); the QR code that was shown runs out by itself within a
  /// minute. The text code and its rotation are left alone.
  void _leaveScreen() {
    if (_away) return;
    _away = true;
    _qrTimer?.cancel();
    if (mounted) setState(() => _qr = null);
  }

  /// Back on screen: a new QR code at once, and its rotation again.
  Future<void> _newQrCode() async {
    _qrTimer?.cancel();
    await _newCode(TicketKind.qr);
    if (!mounted || _away || _closed) return;
    _qrTimer?.cancel();
    _qrTimer = Timer.periodic(
      AddDeviceView.qrEvery,
      (_) => _newCode(TicketKind.qr),
    );
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _app = AppScope.read(context);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _notices?.cancel();
    _spent?.cancel();
    _windowHidden?.cancel();
    _qrTimer?.cancel();
    _textTimer?.cancel();
    _field.dispose();
    // The codes this page showed stop working with it. A pairing that is
    // already under way goes on.
    unawaited(_app.voidPairingTickets().catchError((Object _) {}));
    super.dispose();
  }

  void _close() {
    if (_closed || !mounted) return;
    final route = ModalRoute.of(context);
    if (route == null) return;
    _closed = true;
    final navigator = Navigator.of(context);
    // The scanner may be open on top of this page.
    navigator.popUntil((r) => r == route || r.isFirst);
    if (route.isCurrent) navigator.pop();
  }

  // ------------------------------------------------------------ own codes

  Future<void> _startCodes() async {
    _qrTimer?.cancel();
    _textTimer?.cancel();
    setState(() => _codeError = null);
    await Future.wait([_newCode(TicketKind.qr), _newCode(TicketKind.text)]);
    if (!mounted || _codeError != null || _closed) return;
    if (!_away) {
      _qrTimer?.cancel();
      _qrTimer = Timer.periodic(
        AddDeviceView.qrEvery,
        (_) => _newCode(TicketKind.qr),
      );
    }
    _textTimer?.cancel();
    _textTimer = Timer.periodic(
      AddDeviceView.textEvery,
      (_) => _newCode(TicketKind.text),
    );
  }

  Future<void> _newCode(TicketKind kind) async {
    try {
      final platform = AppScope.platformOf(context);
      final ticket = await _app.createPairingTicket(kind);
      final noNetwork = !await platform.hasNetwork();
      if (!mounted) return;
      // A QR code made while the app was on its way out is not shown (it
      // runs out by itself); the text code is kept as usual.
      if (kind == TicketKind.qr && _away) return;
      setState(() {
        _noNetwork = noNetwork;
        if (kind == TicketKind.qr) {
          _qr = ticket;
        } else {
          _text = ticket;
        }
      });
    } catch (e) {
      // A code that could not be replaced: the one on screen stays (until
      // it runs out); with none of this kind, say so.
      if (mounted && (kind == TicketKind.qr ? _qr : _text) == null) {
        setState(() => _codeError = e);
      }
    }
  }

  Future<void> _copy() async {
    final ticket = _text;
    if (ticket == null) return;
    final l = L10n.of(context);
    final messenger = ScaffoldMessenger.of(context);
    await AppScope.platformOf(context).copyText(ticket);
    messenger.showSnackBar(SnackBar(content: Text(l.pairTicketCopied)));
  }

  // ------------------------------------------------- the other one's code

  Future<void> _pair(String ticket) async {
    final l = L10n.of(context);
    // Without any network and without Bluetooth there is no path to the
    // other device: say so now rather than wait out the attempt.
    final bluetooth = _app.bluetoothAttached;
    final online = await AppScope.platformOf(context).hasNetwork();
    if (!bluetooth && !online) {
      if (mounted) setState(() => _error = l.pairNoNetwork);
      return;
    }
    if (!mounted) return;
    await _follow(_app.pair(ticket), bluetoothOnly: !online);
  }

  /// Shows [pairing] under way, then how it ended: the page closes when
  /// the two devices are together, or says what went wrong and what to do.
  /// [bluetoothOnly]: this device had no network, so Bluetooth was the
  /// only way to the other device.
  Future<void> _follow(
    Future<void> pairing, {
    bool bluetoothOnly = false,
  }) async {
    final l = L10n.of(context);
    setState(() {
      _pairing = true;
      _error = null;
    });
    try {
      await pairing;
      _close();
    } on BackendException catch (e) {
      if (!mounted) return;
      setState(() {
        _pairing = false;
        _error = _pairError(l, e.code, bluetoothOnly: bluetoothOnly);
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        _pairing = false;
        _error = bluetoothOnly ? l.pairJoinFailedBluetooth : l.pairJoinFailed;
      });
    }
  }

  /// Why a pairing failed, in words that say what to do next. Without a
  /// network the reasons that are about reaching the other device point at
  /// Bluetooth (being close, both having it on).
  String _pairError(L10n l, String code, {required bool bluetoothOnly}) {
    if (bluetoothOnly) {
      switch (code) {
        case 'pairing_unreachable':
          return l.pairJoinFailedBluetooth;
        case 'pairing_interrupted':
          return l.errPairingInterruptedBluetooth;
      }
    }
    return errorText(l, code);
  }

  Future<void> _scan() async {
    final ticket = await Navigator.of(
      context,
    ).push<String>(MaterialPageRoute(builder: (context) => const ScanPage()));
    if (ticket != null && mounted) {
      _field.text = ticket;
      await _pair(ticket);
    }
  }

  // ---------------------------------------------------------------- build

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;

    final body = ListView(
      shrinkWrap: widget.inDialog,
      padding: const EdgeInsets.fromLTRB(20, 4, 20, 24),
      children: [
        Text(
          l.pairHowTo,
          style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
        ),
        const SizedBox(height: 16),
        _ownCodes(context),
        const SizedBox(height: 20),
        Divider(height: 1, color: c.line),
        const SizedBox(height: 20),
        _otherCode(context),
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

  /// This device's QR code and (partly hidden) text code.
  Widget _ownCodes(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final qr = _qr;
    final text = _text;

    if (_codeError != null) {
      return Column(
        children: [
          Text(l.pairTicketFailed, style: context.text.bodyMedium),
          const SizedBox(height: 12),
          OutlinedButton(onPressed: _startCodes, child: Text(l.retry)),
        ],
      );
    }
    if (text == null) {
      return const Padding(
        padding: EdgeInsets.all(48),
        child: Center(child: FbSpinner(size: 22)),
      );
    }
    // With Bluetooth a device nearby can pair without any network. Checked
    // on every build: the permission dialog of the first visit may still be
    // open when the code is made.
    final unreachable = _noNetwork && !AppScope.of(context).bluetoothAttached;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (unreachable) ...[
          Text(
            l.pairInviteNoNetwork,
            key: const ValueKey('pair-invite-offline'),
            style: context.text.bodyMedium!.copyWith(color: c.danger),
          ),
          const SizedBox(height: 12),
        ],
        // The QR code is made again whenever the app comes back on screen:
        // until it is there, its place waits (the text code stays usable).
        Center(
          child: qr == null
              ? const SizedBox(
                  key: ValueKey('pair-qr-waiting'),
                  width: 216,
                  height: 216,
                  child: Center(child: FbSpinner(size: 22)),
                )
              : QrView(key: const ValueKey('pair-qr'), data: qr, size: 216),
        ),
        const SizedBox(height: 16),
        Container(
          padding: const EdgeInsets.fromLTRB(12, 10, 6, 10),
          decoration: BoxDecoration(
            color: c.fog,
            borderRadius: BorderRadius.circular(FbShape.control),
          ),
          child: Row(
            children: [
              Expanded(
                // Only the visible part is ever rendered: there is nothing
                // here to select or read out that completes the code.
                child: Text(
                  '${visibleTicketPart(text)}…••••••••',
                  key: const ValueKey('pair-code'),
                  maxLines: 1,
                  overflow: TextOverflow.fade,
                  softWrap: false,
                  semanticsLabel: l.pairCodeHidden,
                  style: FbType.monoStyle(12, color: c.inkSoft),
                ),
              ),
              const SizedBox(width: 8),
              TextButton.icon(
                onPressed: _copy,
                icon: const Icon(Icons.copy_rounded, size: 16),
                label: Text(l.pairCopyTicket),
              ),
            ],
          ),
        ),
      ],
    );
  }

  /// Scan (where there is a camera) or paste the other device's code.
  Widget _otherCode(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final canScan = AppScope.platformOf(context).canScan;
    final canAdd = !_pairing && _field.text.trim().isNotEmpty;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (canScan) ...[
          FilledButton.icon(
            onPressed: _pairing ? null : _scan,
            icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
            label: Text(l.pairScan),
          ),
          const SizedBox(height: 20),
        ],
        Text(l.pairOrPaste, style: context.text.labelMedium),
        const SizedBox(height: 8),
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
            errorMaxLines: 5,
            fillColor: c.fog,
          ),
          onChanged: (_) => setState(() => _error = null),
        ),
        if (_pairing) ...[
          const SizedBox(height: 12),
          Row(
            key: const ValueKey('join-progress'),
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              const FbSpinner(size: 18),
              const SizedBox(width: 10),
              Text(l.pairAdding, style: context.text.bodyMedium),
            ],
          ),
        ],
        const SizedBox(height: 12),
        Align(
          alignment: Alignment.centerRight,
          child: canScan
              ? OutlinedButton(
                  onPressed: canAdd ? () => _pair(_field.text) : null,
                  child: Text(_pairing ? l.pairAdding : l.pairAdd),
                )
              : FilledButton(
                  onPressed: canAdd ? () => _pair(_field.text) : null,
                  child: Text(_pairing ? l.pairAdding : l.pairAdd),
                ),
        ),
      ],
    );
  }
}
