import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';

import '../../l10n/gen/l10n.dart';
import '../../src/rust/api/probe.dart';
import '../../theme/theme.dart';
import '../widgets/page_frame.dart';

/// Hides the last two octets of public IPv4 addresses, so a screenshot or a
/// pasted log does not give away where the user is.
String maskPublicAddr(String addr) {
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

/// Runs the same check as [ProbePage] with no UI and writes the result to the
/// log (prefix `FB_PROBE`). Used with `--open=probe`, so the check can be read
/// from logcat even when no frame is ever drawn (screen off, device locked).
Future<void> runHeadlessProbe() async {
  void log(String line) => debugPrint('FB_PROBE headless $line');
  var events = 0;
  final sub = watchProbe(ticks: 12).listen((event) {
    events++;
    log('stream event $events: ${event.runtimeType}');
  }, onError: (Object e) => log('stream error: $e'));
  try {
    final probe = await probeIroh(waitRelaySecs: 20);
    log('endpoint_id=${probe.endpointId}');
    log('relay_url=${probe.relayUrl} connected=${probe.relayConnected}');
    log('direct_addrs=${probe.directAddrs.map(maskPublicAddr).join(",")}');
    log('bound_sockets=${probe.boundSockets.join(",")}');
    log(
      'elapsed_ms=${probe.elapsedMs} call_count=${probe.callCount} '
      'android_context_installed=${probe.androidContextInstalled}',
    );
    for (final line in probe.diagnostics) {
      log('diag: $line');
    }
  } catch (e) {
    log('FAILED: $e');
  }
  if (Platform.isAndroid) {
    try {
      log(
        'storage: ${await probeDownloadDir(dir: '/storage/emulated/0/Download/FerryBeam')}',
      );
    } catch (e) {
      log('storage FAILED: $e');
    }
  }
  await Future<void>.delayed(const Duration(seconds: 14));
  await sub.cancel();
  log('done, $events stream events received');
}

/// Phase-one toolchain check: binds an iroh endpoint through
/// flutter_rust_bridge, shows its EndpointId and relay, and listens to a
/// Rust-to-Dart event stream. Everything it learns is also written to the log
/// with the prefix `FB_PROBE` so it can be read from logcat or stdout.
class ProbePage extends StatefulWidget {
  const ProbePage({super.key});

  @override
  State<ProbePage> createState() => _ProbePageState();
}

class _ProbePageState extends State<ProbePage> {
  IrohProbe? _probe;
  String? _error;
  bool _running = false;
  StreamSubscription<ProbeEvent>? _events;
  int _eventCount = 0;
  String? _lastEvent;
  String? _storage;

  @override
  void initState() {
    super.initState();
    _run();
  }

  @override
  void dispose() {
    _events?.cancel();
    super.dispose();
  }

  void _log(String line) => debugPrint('FB_PROBE $line');

  Future<void> _run() async {
    setState(() {
      _running = true;
      _error = null;
    });
    _events ??= watchProbe(ticks: 0).listen(
      (event) {
        final text = switch (event) {
          ProbeEvent_Tick(:final seq, :final uptimeMs) =>
            'tick #$seq, up ${uptimeMs ~/ BigInt.from(1000)} s',
          ProbeEvent_Relay(:final url, :final connected) =>
            'relay ${url ?? "-"} connected=$connected',
          ProbeEvent_DirectAddrs(:final addrs) =>
            'direct addrs: ${addrs.length}',
          ProbeEvent_Done() => 'done',
        };
        if (_eventCount < 12 || event is! ProbeEvent_Tick) {
          _log('stream event ${_eventCount + 1}: $text');
        }
        if (mounted) {
          setState(() {
            _eventCount++;
            _lastEvent = text;
          });
        }
      },
      onError: (Object e) => _log('stream error: $e'),
    );
    try {
      final probe = await probeIroh(waitRelaySecs: 20);
      _log('endpoint_id=${probe.endpointId}');
      _log('relay_url=${probe.relayUrl} connected=${probe.relayConnected}');
      _log('direct_addrs=${probe.directAddrs.map(maskPublicAddr).join(",")}');
      _log('bound_sockets=${probe.boundSockets.join(",")}');
      _log(
        'elapsed_ms=${probe.elapsedMs} call_count=${probe.callCount} '
        'android_context_installed=${probe.androidContextInstalled}',
      );
      for (final line in probe.diagnostics) {
        _log('diag: $line');
      }
      if (mounted) setState(() => _probe = probe);
    } catch (e) {
      _log('FAILED: $e');
      if (mounted) setState(() => _error = '$e');
    }
    if (Platform.isAndroid) {
      try {
        final result = await probeDownloadDir(
          dir: '/storage/emulated/0/Download/FerryBeam',
        );
        _log('storage: $result');
        if (mounted) setState(() => _storage = result);
      } catch (e) {
        _log('storage FAILED: $e');
        if (mounted) setState(() => _storage = 'failed: $e');
      }
    }
    if (mounted) setState(() => _running = false);
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final probe = _probe;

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
                      child: row(l.probeFailed, _error!, color: c.danger),
                    )
                  else if (probe == null)
                    PaperCard(
                      child: Padding(
                        padding: const EdgeInsets.all(16),
                        child: Row(
                          children: [
                            const SizedBox(
                              width: 16,
                              height: 16,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            ),
                            const SizedBox(width: 12),
                            Text(l.probeRunning),
                          ],
                        ),
                      ),
                    )
                  else
                    PaperCard(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: [
                          row(l.probeEndpointId, probe.endpointId),
                          const Divider(indent: 16),
                          row(
                            l.probeRelay,
                            probe.relayUrl == null
                                ? l.probeRelayNone
                                : '${probe.relayUrl}'
                                      '${probe.relayConnected ? "" : "  (${l.probeRelayNone})"}',
                            color: probe.relayConnected ? c.direct : c.relay,
                          ),
                          const Divider(indent: 16),
                          row(l.probeElapsed, '${probe.elapsedMs} ms'),
                          const Divider(indent: 16),
                          row(
                            l.probeDirectAddrs,
                            probe.directAddrs.isEmpty
                                ? l.probeNone
                                : probe.directAddrs.join('\n'),
                          ),
                          const Divider(indent: 16),
                          row(l.probeSockets, probe.boundSockets.join('\n')),
                        ],
                      ),
                    ),
                  const SizedBox(height: 16),
                  PaperCard(
                    child: row(
                      l.probeStream,
                      _lastEvent == null
                          ? l.probeStreamWaiting
                          : '$_eventCount: $_lastEvent',
                      color: _lastEvent == null ? c.inkSoft : c.direct,
                    ),
                  ),
                  if (_storage != null) ...[
                    const SizedBox(height: 16),
                    PaperCard(
                      child: row(
                        l.probeStorage,
                        _storage!,
                        color: _storage!.startsWith('ok') ? c.direct : c.danger,
                      ),
                    ),
                  ],
                  if (probe != null) ...[
                    const SizedBox(height: 16),
                    PaperCard(
                      child: row(
                        l.probeDiagnostics,
                        probe.diagnostics.isEmpty
                            ? l.probeNone
                            : probe.diagnostics.join('\n'),
                        color: probe.diagnostics.isEmpty ? c.inkSoft : c.relay,
                      ),
                    ),
                  ],
                  const SizedBox(height: 16),
                  Align(
                    alignment: Alignment.centerLeft,
                    child: OutlinedButton(
                      onPressed: _running ? null : _run,
                      child: Text(l.probeRun),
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
