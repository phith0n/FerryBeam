import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../backend/connection_choice.dart';
import '../../backend/relay_choice.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/relay_probe.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/page_frame.dart';
import '../widgets/route_glyph.dart';
import 'diagnostics_page.dart';

/// Asks before a change that restarts the network endpoint while files are
/// moving (every connection drops for a few seconds). Returns whether to go
/// ahead.
Future<bool> _confirmIfBusy(BuildContext context) async {
  final app = AppScope.read(context);
  final busy =
      app.activeTransfers.isNotEmpty ||
      app.uploads.isNotEmpty ||
      app.preparing.isNotEmpty;
  if (!busy) return true;
  final l = L10n.of(context);
  final ok = await showFbDialog<bool>(
    context: context,
    builder: (context) => FbAlertDialog(
      title: Text(l.relaySwitchTitle),
      content: Text(l.relaySwitchBusy),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.of(context).pop(false),
        ),
        FbDialogAction(
          label: l.relaySwitchConfirm,
          primary: true,
          onPressed: () => Navigator.of(context).pop(true),
        ),
      ],
    ),
  );
  return ok == true;
}

/// "Advanced settings", a page of its own (opened from a row on the
/// settings page): which server connects devices that are not on the same
/// network, what may go over the slow line, the mailbox server, and the
/// connection diagnostics. "Use default" undoes the connection choices.
class AdvancedSettingsPage extends StatelessWidget {
  const AdvancedSettingsPage({super.key});

  static Future<void> open(BuildContext context) => Navigator.of(
    context,
  ).push(MaterialPageRoute<void>(builder: (_) => const AdvancedSettingsPage()));

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final view = app.connection;
    final settings = app.settings;
    return SubPage(
      title: l.advancedSettings,
      children: [
        SectionLabel(l.advancedServer),
        const ServerChoice(),
        const SizedBox(height: 24),
        SectionLabel(l.advancedSlowLine),
        const SlowLineChoice(),
        if (view != null && !view.isDefault) ...[
          const SizedBox(height: 12),
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton(
              key: const ValueKey('advanced-reset'),
              onPressed: () async {
                if (!await _confirmIfBusy(context)) return;
                await app.resetConnection();
              },
              child: Text(l.settingsUseDefault),
            ),
          ),
        ],
        if (settings != null) ...[
          const SizedBox(height: 24),
          PaperCard(
            child: SettingRow(
              title: l.settingsServerUrl,
              subtitle: settings.serverUrl ?? l.settingsDefault,
              subtitleMono: settings.serverUrl != null,
              trailing: TextButton(
                onPressed: () async {
                  final result = await showFbDialog<_UrlResult>(
                    context: context,
                    builder: (context) => _UrlDialog(
                      title: l.settingsServerUrl,
                      hint: l.settingsServerUrlHint,
                      current: settings.serverUrl,
                    ),
                  );
                  if (result == null) return;
                  final url = result.url;
                  await app.updateSettings(
                    url == null
                        ? settings.copyWith(clearServerUrl: true)
                        : settings.copyWith(serverUrl: url),
                  );
                },
                child: Text(l.change),
              ),
            ),
          ),
        ],
        const SizedBox(height: 24),
        PaperCard(
          child: SettingRow(
            key: const ValueKey('open-diagnostics'),
            title: l.diagTitle,
            subtitle: l.diagEntryHint,
            onTap: () => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => const DiagnosticsPage()),
            ),
            trailing: Icon(Icons.chevron_right_rounded, color: c.inkFaint),
          ),
        ),
      ],
    );
  }
}

class _UrlResult {
  const _UrlResult(this.url);

  final String? url;
}

class _UrlDialog extends StatefulWidget {
  const _UrlDialog({required this.title, required this.hint, this.current});

  final String title;
  final String hint;
  final String? current;

  @override
  State<_UrlDialog> createState() => _UrlDialogState();
}

class _UrlDialogState extends State<_UrlDialog> {
  late final _controller = TextEditingController(text: widget.current ?? '');
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _save() {
    final text = _controller.text.trim();
    if (text.isEmpty) {
      Navigator.pop(context, const _UrlResult(null));
      return;
    }
    final uri = Uri.tryParse(text);
    final ok =
        uri != null &&
        (uri.scheme == 'https' || uri.scheme == 'http') &&
        uri.host.isNotEmpty;
    if (!ok) {
      setState(() => _error = L10n.of(context).settingsUrlInvalid);
      return;
    }
    Navigator.pop(context, _UrlResult(text));
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    return FbAlertDialog(
      title: Text(widget.title),
      content: SizedBox(
        width: 400,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(widget.hint, style: context.text.bodySmall),
            const SizedBox(height: 12),
            TextField(
              controller: _controller,
              autofocus: true,
              autocorrect: false,
              keyboardType: TextInputType.url,
              style: FbType.monoStyle(13, color: context.fb.ink),
              decoration: InputDecoration(
                hintText: 'https://',
                errorText: _error,
                fillColor: context.fb.fog,
              ),
              onChanged: (_) {
                if (_error != null) setState(() => _error = null);
              },
              onSubmitted: (_) => _save(),
            ),
          ],
        ),
      ),
      actions: [
        if (widget.current != null)
          FbDialogAction(
            label: l.settingsUseDefault,
            onPressed: () => Navigator.pop(context, const _UrlResult(null)),
          ),
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.pop(context),
        ),
        FbDialogAction(label: l.save, primary: true, onPressed: _save),
      ],
    );
  }
}

/// "Connection server" (advanced): FerryBeam's relay (the default), iroh's
/// public relays, the user's own relay, or none (local network only).
/// Whatever is selected is used; nothing is tried on its behalf.
///
/// Self-contained (reads and writes through [AppScope]), so it can also be
/// placed on another page later.
class ServerChoice extends StatefulWidget {
  const ServerChoice({super.key, this.probe});

  /// Defaults to [relayProber].
  final RelayProber? probe;

  @override
  State<ServerChoice> createState() => _ServerChoiceState();
}

class _ServerChoiceState extends State<ServerChoice> {
  /// "Your own relay" is open for editing but not applied yet.
  bool _editingCustom = false;
  final _field = TextEditingController();
  RelayUrlProblem? _problem;
  bool _testing = false;
  RelayProbeResult? _result;

  @override
  void dispose() {
    _field.dispose();
    super.dispose();
  }

  Future<void> _apply(ServerMode server, {String? customUrl}) async {
    if (!await _confirmIfBusy(context)) return;
    if (!mounted) return;
    await AppScope.read(context)
        .updateConnection(server: server, customUrl: customUrl);
    if (mounted) setState(() => _editingCustom = false);
  }

  Future<void> _select(ServerMode server, ConnectionView view) async {
    if (server == ServerMode.custom) {
      final settings = AppScope.read(context).settings;
      setState(() {
        _editingCustom = true;
        _field.text = view.relay == RelayMode.custom
            ? (settings?.relayUrl ?? '')
            : '';
        _problem = null;
        _result = null;
      });
      return;
    }
    setState(() => _editingCustom = false);
    if (server == view.server) return;
    await _apply(server);
  }

  Future<void> _useCustom(ConnectionView view) async {
    final problem = validateRelayUrl(_field.text);
    setState(() => _problem = problem);
    if (problem != null) return;
    final url = _field.text.trim();
    final current = AppScope.read(context).settings?.relayUrl;
    final same =
        view.server == ServerMode.custom &&
        current != null &&
        normalizeRelayUrl(current) == normalizeRelayUrl(url);
    if (same) {
      setState(() => _editingCustom = false);
      return;
    }
    await _apply(ServerMode.custom, customUrl: url);
  }

  Future<void> _test() async {
    final problem = validateRelayUrl(_field.text);
    setState(() {
      _problem = problem;
      _result = null;
    });
    if (problem != null) return;
    setState(() => _testing = true);
    final result = await (widget.probe ?? relayProber)(
      Uri.parse(_field.text.trim()),
    );
    if (!mounted) return;
    setState(() {
      _testing = false;
      _result = result;
    });
  }

  String _problemText(L10n l, RelayUrlProblem problem) => switch (problem) {
    RelayUrlProblem.empty => l.relayUrlEmpty,
    RelayUrlProblem.notHttps => l.relayUrlNotHttps,
    RelayUrlProblem.invalid => l.relayUrlInvalid,
    RelayUrlProblem.hasQuery => l.relayUrlHasQuery,
  };

  String _resultText(L10n l, RelayProbeResult result) => switch (result) {
    RelayProbeOk(:final elapsed) => l.relayTestOk(elapsed.inMilliseconds),
    RelayProbeFailed(:final reason, :final status) => switch (reason) {
      RelayProbeFailure.notFound => l.relayTestNotFound,
      RelayProbeFailure.timeout => l.relayTestTimeout,
      RelayProbeFailure.certificate => l.relayTestCertificate,
      RelayProbeFailure.unexpectedStatus => l.relayTestStatus(status ?? 0),
      RelayProbeFailure.unreachable => l.relayTestUnreachable,
    },
  };

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final view = app.connection;
    if (view == null) return const SizedBox.shrink();
    final shown = _editingCustom ? ServerMode.custom : view.server;

    Widget option(ServerMode server) {
      final (title, body, route) = switch (server) {
        ServerMode.official => (
          l.relayOfficial,
          l.relayOfficialBody,
          PeerConnection.relay,
        ),
        ServerMode.irohPublic => (
          l.relayIroh,
          l.relayIrohBody,
          PeerConnection.relay,
        ),
        ServerMode.custom => (
          l.relayCustom,
          l.relayCustomBody,
          PeerConnection.relay,
        ),
        ServerMode.lanOnly => (
          l.serverLanOnly,
          l.serverLanOnlyBody,
          PeerConnection.offline,
        ),
      };
      final showAddress =
          server == ServerMode.custom &&
          view.server == ServerMode.custom &&
          !_editingCustom;
      return ChoiceRow(
        key: ValueKey('server-${server.name}'),
        title: title,
        body: body,
        route: route,
        detail: showAddress ? app.settings?.relayUrl : null,
        selected: shown == server,
        enabled: true,
        onTap: () => _select(server, view),
      );
    }

    final editor = Padding(
      padding: EdgeInsets.fromLTRB(useCupertino(context) ? 16 : 52, 0, 16, 16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          TextField(
            key: const ValueKey('relay-custom-field'),
            controller: _field,
            autofocus: _field.text.isEmpty,
            keyboardType: TextInputType.url,
            autocorrect: false,
            style: FbType.monoStyle(13, color: c.ink),
            decoration: InputDecoration(
              hintText: 'https://relay.example.com',
              errorText: _problem == null ? null : _problemText(l, _problem!),
              errorMaxLines: 3,
              isDense: true,
            ),
            onChanged: (_) {
              if (_problem != null || _result != null) {
                setState(() {
                  _problem = null;
                  _result = null;
                });
              }
            },
            onSubmitted: (_) => _useCustom(view),
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              OutlinedButton(
                onPressed: _testing ? null : _test,
                child: Text(l.relayCustomTest),
              ),
              FilledButton(
                onPressed: () => _useCustom(view),
                child: Text(l.relayCustomUse),
              ),
            ],
          ),
          if (_testing || _result != null) ...[
            const SizedBox(height: 10),
            Text(
              _testing ? l.relayTesting : _resultText(l, _result!),
              key: const ValueKey('relay-test-result'),
              style: context.text.bodySmall!.copyWith(
                color: _result is RelayProbeOk
                    ? c.direct
                    : (_result == null ? c.inkSoft : c.danger),
              ),
            ),
          ],
        ],
      ),
    );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(2, 0, 2, 10),
          child: Text(l.advancedServerIntro, style: context.text.bodySmall),
        ),
        PaperCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (i, server) in ServerMode.values.indexed) ...[
                if (i > 0) Divider(indent: useCupertino(context) ? 16 : 52),
                option(server),
                if (server == ServerMode.custom && _editingCustom) editor,
              ],
            ],
          ),
        ),
        Padding(
          padding: const EdgeInsets.only(top: 8, left: 2),
          child: Text(l.relaySwitchNote, style: context.text.bodySmall),
        ),
      ],
    );
  }
}

/// A size limit as the user picks it: whole megabytes without decimals
/// ("10 MB", not "10.0 MB").
String _roundSize(int bytes) {
  const mb = 1024 * 1024;
  return bytes % mb == 0 ? '${bytes ~/ mb} MB' : formatBytes(bytes);
}

/// "Files over a slow line (relay or Bluetooth)" (advanced): ask above a
/// size picked on a slider (the default, 10 MB; the last stop is "no
/// limit"), or never. Applies with "local network only" too, where
/// Bluetooth is the slow line.
class SlowLineChoice extends StatefulWidget {
  const SlowLineChoice({super.key});

  @override
  State<SlowLineChoice> createState() => _SlowLineChoiceState();
}

class _SlowLineChoiceState extends State<SlowLineChoice> {
  /// Slider position while it is being dragged; saved on release.
  double? _dragging;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final view = app.connection;
    if (view == null) return const SizedBox.shrink();
    final never = view.slowFiles.never;
    final cap = app.relayCapBytes;
    final last = slowLimitStops.length - 1;
    final index = _dragging?.round() ?? slowLimitStopIndex(view.askAbove);
    final stop = slowLimitStops[index];
    String stopLabel(int? bytes) =>
        bytes == null ? l.slowNoLimit : _roundSize(bytes);

    Future<void> save(SlowFiles rule) async {
      if (rule != view.slowFiles) {
        await app.updateConnection(server: view.server, slowFiles: rule);
      }
      if (mounted) setState(() => _dragging = null);
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(2, 0, 2, 10),
          child: Text(l.slowLineIntro, style: context.text.bodySmall),
        ),
        PaperCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              ChoiceRow(
                key: const ValueKey('slow-ask'),
                title: stop == null
                    ? l.slowAskNone
                    : l.slowAskAbove(_roundSize(stop)),
                body: l.slowAskAboveBody,
                selected: !never,
                enabled: true,
                onTap: () => save(view.askAbove),
              ),
              if (!never)
                Padding(
                  padding: const EdgeInsets.fromLTRB(8, 0, 8, 10),
                  child: Column(
                    children: [
                      Slider(
                        key: const ValueKey('slow-limit'),
                        min: 0,
                        max: last.toDouble(),
                        divisions: last,
                        value: index.toDouble(),
                        label: stopLabel(stop),
                        semanticFormatterCallback: (v) =>
                            stopLabel(slowLimitStops[v.round()]),
                        activeColor: c.ink,
                        onChanged: (v) => setState(() => _dragging = v),
                        onChangeEnd: (v) {
                          final bytes = slowLimitStops[v.round()];
                          save(
                            bytes == null
                                ? const SlowFiles.unlimited()
                                : SlowFiles.askAbove(bytes),
                          );
                        },
                      ),
                      Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 12),
                        child: Row(
                          mainAxisAlignment: MainAxisAlignment.spaceBetween,
                          children: [
                            Text(
                              stopLabel(slowLimitStops.first),
                              style: context.text.bodySmall,
                            ),
                            Text(
                              stopLabel(null),
                              style: context.text.bodySmall,
                            ),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              Divider(indent: useCupertino(context) ? 16 : 52),
              ChoiceRow(
                key: const ValueKey('slow-never'),
                title: l.slowDirectOnly,
                body: l.slowDirectOnlyBody,
                route: PeerConnection.direct,
                selected: never,
                enabled: true,
                onTap: () => save(const SlowFiles.never()),
              ),
            ],
          ),
        ),
        if (cap != null)
          Padding(
            padding: const EdgeInsets.only(top: 8, left: 2),
            child: Text(
              l.slowRelayCap(_roundSize(cap)),
              key: const ValueKey('slow-relay-cap'),
              style: context.text.bodySmall,
            ),
          ),
      ],
    );
  }
}

/// One option of a single-choice list: a radio dot, a title (with the route
/// glyph the option leads to), one line of explanation.
class ChoiceRow extends StatelessWidget {
  const ChoiceRow({
    super.key,
    required this.title,
    this.body,
    required this.selected,
    required this.enabled,
    required this.onTap,
    this.route,
    this.detail,
  });

  final String title;

  /// One line of explanation; none for plain choices (sizes, for example).
  final String? body;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;
  final PeerConnection? route;

  /// Extra line in monospace (the user's own relay address).
  final String? detail;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    // iPhone: a checkmark on the right, as in the phone's own settings.
    final ios = useCupertino(context);
    return Semantics(
      inMutuallyExclusiveGroup: true,
      checked: selected,
      enabled: enabled,
      child: InkWell(
        onTap: enabled ? onTap : null,
        mouseCursor: fbClickCursor,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              if (!ios) ...[
                Padding(
                  padding: const EdgeInsets.only(top: 1),
                  child: Container(
                    width: 20,
                    height: 20,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      border: Border.all(
                        color: selected ? c.ink : c.inkFaint,
                        width: selected ? 6 : 1.5,
                      ),
                    ),
                  ),
                ),
                const SizedBox(width: 16),
              ],
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Wrap(
                      spacing: 10,
                      runSpacing: 4,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        Text(
                          title,
                          style: context.text.titleSmall!.copyWith(
                            fontSize: 15,
                          ),
                        ),
                        if (route != null)
                          RouteGlyph(
                            route!,
                            width: 26,
                            color: selected ? null : c.inkFaint,
                          ),
                      ],
                    ),
                    if (body != null) ...[
                      const SizedBox(height: 4),
                      Text(body!, style: context.text.bodySmall),
                    ],
                    if (detail != null) ...[
                      const SizedBox(height: 4),
                      Text(
                        detail!,
                        style: FbType.monoStyle(12.5, color: c.inkSoft),
                      ),
                    ],
                  ],
                ),
              ),
              if (ios)
                SizedBox(
                  width: 28,
                  child: selected
                      ? Icon(
                          Icons.check_rounded,
                          key: const ValueKey('choice-check'),
                          size: 22,
                          color: c.ink,
                        )
                      : null,
                ),
            ],
          ),
        ),
      ),
    );
  }
}
