import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import '../widgets/page_frame.dart';

/// "Connection diagnostics" (advanced settings): the relay in effect and
/// whether it is connected, the path to every device, and the end of the
/// persistent log (newest line first), refreshed every few seconds. "Copy
/// log" copies up to [copyBytes] of it. Addresses and ids in the log are
/// masked by the core before they are written.
class DiagnosticsPage extends StatefulWidget {
  const DiagnosticsPage({super.key});

  static const refreshInterval = Duration(seconds: 3);

  /// How much of the log is shown, and how much "Copy log" copies.
  static const shownBytes = 64 * 1024;
  static const shownLines = 300;
  static const copyBytes = 1024 * 1024;

  @override
  State<DiagnosticsPage> createState() => _DiagnosticsPageState();
}

class _DiagnosticsPageState extends State<DiagnosticsPage> {
  Timer? _timer;
  bool? _relayConnected;
  Circle? _circle;
  List<String> _lines = const [];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _refresh());
    _timer = Timer.periodic(DiagnosticsPage.refreshInterval, (_) => _refresh());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _refresh() async {
    if (!mounted) return;
    final backend = AppScope.of(context).backend;
    try {
      final relay = await backend.relayConnected();
      final circle = await backend.circle();
      final log = await backend.readLog(maxBytes: DiagnosticsPage.shownBytes);
      if (!mounted) return;
      setState(() {
        _relayConnected = relay;
        _circle = circle;
        _lines = log
            .split('\n')
            .where((l) => l.isNotEmpty)
            .toList()
            .reversed
            .take(DiagnosticsPage.shownLines)
            .toList();
      });
    } on Object {
      // The node is restarting (settings changed); the next tick catches up.
    }
  }

  Future<void> _copy() async {
    final app = AppScope.of(context);
    final platform = AppScope.platformOf(context);
    final messenger = ScaffoldMessenger.of(context);
    final copied = L10n.of(context).copied;
    final text = await app.backend.readLog(maxBytes: DiagnosticsPage.copyBytes);
    await platform.copyText(text);
    messenger.showSnackBar(SnackBar(content: Text(copied)));
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final settings = AppScope.of(context).settings;
    final circle = _circle;
    final relayOff = settings?.relayPolicy == RelayPolicy.offline;

    Widget row(String label, String value, {Color? color, Key? key}) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(label, style: context.text.labelSmall),
          const SizedBox(height: 3),
          SelectableText(
            value,
            key: key,
            style: FbType.monoStyle(12.5, color: color ?? c.ink),
          ),
        ],
      ),
    );

    final setting = switch (settings) {
      null => '—',
      _ when relayOff => l.serverLanOnly,
      NodeSettings(relayMode: RelayMode.official) => l.relayOfficial,
      NodeSettings(relayMode: RelayMode.irohPublic) => l.relayIroh,
      NodeSettings(relayMode: RelayMode.custom) => l.relayCustom,
    };
    final relayUrl = circle?.self.relayUrl ?? settings?.relayUrl;

    String peerLine(Member m) {
      final ms = m.rtt?.inMilliseconds;
      final rtt = ms == null ? '' : '  ${ms == 0 ? '<1' : ms} ms';
      return switch (m.connection) {
        PeerConnection.offline => l.diagPeerOffline,
        PeerConnection.direct => '${l.diagPeerDirect}$rtt',
        PeerConnection.relay => '${l.diagPeerRelay}$rtt',
        PeerConnection.bluetooth => '${l.diagPeerBluetooth}$rtt',
      };
    }

    final others = circle?.others ?? const <Member>[];

    return Scaffold(
      appBar: AppBar(title: Text(l.diagTitle)),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
        children: [
          Align(
            alignment: Alignment.topLeft,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 640),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  SectionLabel(l.diagStatus),
                  PaperCard(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        row(l.diagRelaySetting, setting),
                        if (!relayOff) ...[
                          const Divider(indent: 16),
                          row(l.diagRelayUrl, relayUrl ?? '—'),
                          const Divider(indent: 16),
                          row(
                            l.diagRelayConnection,
                            switch (_relayConnected) {
                              null => '…',
                              true => l.diagConnected,
                              false => l.diagNotConnected,
                            },
                            key: const ValueKey('diag-relay-connected'),
                            color: _relayConnected == true ? c.direct : c.relay,
                          ),
                        ],
                      ],
                    ),
                  ),
                  const SizedBox(height: 16),
                  SectionLabel(l.diagDevices),
                  PaperCard(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        if (others.isEmpty) row(l.diagDevices, l.diagNoDevices),
                        for (final (i, m) in others.indexed) ...[
                          if (i > 0) const Divider(indent: 16),
                          row(
                            m.device.name,
                            peerLine(m),
                            color: switch (m.connection) {
                              PeerConnection.direct => c.direct,
                              PeerConnection.relay => c.relay,
                              PeerConnection.bluetooth => c.bluetooth,
                              PeerConnection.offline => c.inkSoft,
                            },
                          ),
                        ],
                      ],
                    ),
                  ),
                  const SizedBox(height: 16),
                  Row(
                    children: [
                      Expanded(child: SectionLabel(l.diagLog)),
                      TextButton.icon(
                        key: const ValueKey('diag-copy-log'),
                        onPressed: _copy,
                        icon: const Icon(Icons.copy_rounded, size: 16),
                        label: Text(l.diagCopyLog),
                      ),
                    ],
                  ),
                  PaperCard(
                    child: Padding(
                      padding: const EdgeInsets.all(12),
                      child: SelectableText(
                        _lines.isEmpty ? l.diagLogEmpty : _lines.join('\n'),
                        key: const ValueKey('diag-log'),
                        style: FbType.monoStyle(11, color: c.inkSoft),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
