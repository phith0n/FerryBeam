import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../backend/rust_backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../src/rust/api/node.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import '../widgets/page_frame.dart';

/// Hides the last two octets of public IPv4 addresses, so a screenshot or a
/// pasted log does not give away where the user is.
String maskPublicAddr(String addr) {
  // IPv6: keep link-local and unique-local, shorten global ones to the
  // first two groups.
  final v6 = RegExp(r'^\[([0-9a-fA-F:]+)\](:\d+)$').firstMatch(addr);
  if (v6 != null) {
    final groups = v6[1]!.split(':');
    final first = groups.first.toLowerCase();
    if (first.startsWith('fe8') ||
        first.startsWith('fc') ||
        first.startsWith('fd') ||
        v6[1] == '::1') {
      return addr;
    }
    return '[${groups.take(2).join(':')}:x:x…]${v6[2]}';
  }
  final m = RegExp(r'^(\d+)\.(\d+)\.\d+\.\d+(:\d+)$').firstMatch(addr);
  if (m == null) return addr;
  final a = int.parse(m[1]!);
  final b = int.parse(m[2]!);
  final private =
      a == 10 ||
      a == 127 ||
      (a == 172 && b >= 16 && b <= 31) ||
      (a == 192 && b == 168) ||
      (a == 169 && b == 254) ||
      (a == 100 && b >= 64 && b <= 127);
  return private ? addr : '$a.$b.x.x${m[3]}';
}

/// Connection diagnostics of the running node: this device's ID, relay and
/// direct addresses, and the path to every member. Read from the real core
/// (`RustBackend`), refreshed every two seconds.
class ProbePage extends StatefulWidget {
  const ProbePage({super.key, required this.backend});

  final RustBackend backend;

  @override
  State<ProbePage> createState() => _ProbePageState();
}

class _ProbePageState extends State<ProbePage> {
  FbDevice? _device;
  Object? _error;
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _refresh();
    _timer = Timer.periodic(const Duration(seconds: 2), (_) => _refresh());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _refresh() async {
    try {
      final device = await widget.backend.rawDevice();
      if (mounted) setState(() => _device = device);
    } catch (e) {
      if (mounted) setState(() => _error = e);
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final device = _device;
    final circle = AppScope.of(context).circle;

    Widget row(String label, String value, {Color? color}) => Padding(
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(label, style: context.text.labelSmall),
          const SizedBox(height: 3),
          SelectableText(
            value,
            style: FbType.monoStyle(12.5, color: color ?? c.ink),
          ),
        ],
      ),
    );

    return Scaffold(
      appBar: AppBar(title: Text(l.probeTitle)),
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
                  if (_error != null)
                    PaperCard(
                      child: row(l.probeFailed, '$_error', color: c.danger),
                    )
                  else if (device == null)
                    const PaperCard(
                      child: Padding(
                        padding: EdgeInsets.all(16),
                        child: SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        ),
                      ),
                    )
                  else
                    PaperCard(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          row(l.probeEndpointId, device.id),
                          const Divider(indent: 16),
                          row(
                            l.probeRelay,
                            device.relayUrl ?? l.probeRelayNone,
                            color: device.relayUrl != null ? c.direct : c.relay,
                          ),
                          const Divider(indent: 16),
                          row(
                            l.probeDirectAddrs,
                            device.directAddrs.isEmpty
                                ? l.probeNone
                                : device.directAddrs
                                      .map(maskPublicAddr)
                                      .join('\n'),
                          ),
                        ],
                      ),
                    ),
                  if (circle != null && circle.others.isNotEmpty) ...[
                    const SizedBox(height: 16),
                    PaperCard(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          for (final m in circle.others)
                            row(
                              m.device.name,
                              '${m.connection.name}  ${m.device.shortId}',
                              color: switch (m.connection.name) {
                                'direct' => c.direct,
                                'relay' => c.relay,
                                _ => c.inkSoft,
                              },
                            ),
                        ],
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
