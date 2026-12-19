import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../backend/connection_choice.dart';
import '../../backend/relay_choice.dart';
import '../../backend/relay_limits.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/relay_probe.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/page_frame.dart';
import '../widgets/route_glyph.dart';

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
  final ok = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      title: Text(l.relaySwitchTitle),
      content: Text(l.relaySwitchBusy),
      actions: [
        TextButton(
          onPressed: () => Navigator.of(context).pop(false),
          child: Text(l.cancel),
        ),
        FilledButton(
          onPressed: () => Navigator.of(context).pop(true),
          child: Text(l.relaySwitchConfirm),
        ),
      ],
    ),
  );
  return ok == true;
}

/// "How devices connect": one line, "Automatic (recommended)" unless the
/// advanced settings were changed, with "Use default" to undo that. The
/// advanced settings themselves sit in a panel that starts closed.
class ConnectionSection extends StatefulWidget {
  const ConnectionSection({
    super.key,
    this.initiallyExpanded = false,
    this.advancedExtra = const [],
  });

  final bool initiallyExpanded;

  /// More advanced settings shown after the two connection choices.
  final List<Widget> advancedExtra;

  @override
  State<ConnectionSection> createState() => _ConnectionSectionState();
}

class _ConnectionSectionState extends State<ConnectionSection> {
  late bool _expanded = widget.initiallyExpanded;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final view = app.connection;
    if (view == null) return const SizedBox.shrink();
    final isDefault = view.isDefault;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        PaperCard(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 14, 10, 14),
            child: Row(
              children: [
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        l.connectionMode,
                        style: context.text.titleSmall!.copyWith(fontSize: 15),
                      ),
                      const SizedBox(height: 3),
                      Text(
                        isDefault ? l.connectionAuto : l.connectionCustom,
                        key: const ValueKey('connection-mode-value'),
                        style: context.text.bodyMedium!.copyWith(color: c.ink),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        isDefault
                            ? l.connectionAutoBody
                            : l.connectionCustomBody,
                        style: context.text.bodySmall,
                      ),
                    ],
                  ),
                ),
                if (!isDefault) ...[
                  const SizedBox(width: 12),
                  TextButton(
                    onPressed: () async {
                      if (!await _confirmIfBusy(context)) return;
                      await app.resetConnection();
                    },
                    child: Text(l.settingsUseDefault),
                  ),
                ],
              ],
            ),
          ),
        ),
        const SizedBox(height: 8),
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton.icon(
            key: const ValueKey('advanced-toggle'),
            onPressed: () => setState(() => _expanded = !_expanded),
            icon: Icon(
              _expanded ? Icons.expand_less_rounded : Icons.expand_more_rounded,
              size: 18,
            ),
            label: Text(l.advancedSettings),
          ),
        ),
        if (_expanded) ...[
          const SizedBox(height: 8),
          SectionLabel(l.advancedServer),
          const ServerChoice(),
          const SizedBox(height: 20),
          SectionLabel(l.advancedSlowLine),
          const SlowLineChoice(),
          ...widget.advancedExtra,
        ],
      ],
    );
  }
}

/// "Connection server" (advanced): automatic, FerryBeam's relay, iroh's
/// public relays, the user's own relay, or none (local network only).
///
/// Self-contained (reads and writes through [AppScope]), so it can also be
/// placed on another page later.
class ServerChoice extends StatefulWidget {
  const ServerChoice({
    super.key,
    this.probe,
    this.official = kOfficialRelay,
    this.officialServer = kOfficialServer,
  });

  /// Defaults to [relayProber].
  final RelayProber? probe;

  /// Build-time addresses; empty means the official relay is not offered.
  final String official;
  final String officialServer;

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
    await AppScope.read(context).updateConnection(
      server: server,
      customUrl: customUrl,
      official: widget.official,
      officialServer: widget.officialServer,
    );
    if (mounted) setState(() => _editingCustom = false);
  }

  Future<void> _select(ServerMode server, ConnectionView view) async {
    if (server == ServerMode.custom) {
      final settings = AppScope.read(context).settings;
      setState(() {
        _editingCustom = true;
        _field.text = view.relay == RelayChoice.custom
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
    final officialAvailable = widget.official.isNotEmpty;

    Widget option(ServerMode server) {
      final (title, body, route) = switch (server) {
        ServerMode.auto => (l.serverAuto, l.serverAutoBody, null),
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
      final available = server != ServerMode.official || officialAvailable;
      final showAddress =
          server == ServerMode.custom &&
          view.server == ServerMode.custom &&
          !_editingCustom;
      return ChoiceRow(
        key: ValueKey('server-${server.name}'),
        title: title,
        body: body,
        route: route,
        tag: available ? null : l.relayOfficialUnavailable,
        detail: showAddress ? app.settings?.relayUrl : null,
        selected: shown == server,
        enabled: available,
        onTap: () => _select(server, view),
      );
    }

    final editor = Padding(
      padding: const EdgeInsets.fromLTRB(52, 0, 16, 16),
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
                if (i > 0) const Divider(indent: 52),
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

/// "Files over a slow line (relay)" (advanced): automatic, ask me each
/// time, or never. Greyed out with "local network only"; the answer is kept
/// for when the user goes back online.
class SlowLineChoice extends StatelessWidget {
  const SlowLineChoice({super.key});

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final view = app.connection;
    if (view == null) return const SizedBox.shrink();
    final lanOnly = view.server == ServerMode.lanOnly;
    final limit = relayFileLimit.maxBytes(
      view.server == ServerMode.lanOnly ? ServerMode.auto : view.server,
    );

    Future<void> pick(SlowLineRule rule) async {
      if (rule == view.rule) return;
      if (!await _confirmIfBusy(context)) return;
      await app.updateConnection(server: view.server, rule: rule);
    }

    Widget option(SlowLineRule rule) {
      final (title, body, route) = switch (rule) {
        SlowLineRule.auto => (
          l.slowAuto,
          l.slowAutoBody(limit == null ? '—' : formatBytes(limit)),
          null,
        ),
        SlowLineRule.askLarge => (
          l.slowAsk,
          l.slowAskBody(formatBytes(app.relayConfirmThreshold)),
          PeerConnection.relay,
        ),
        SlowLineRule.directOnly => (
          l.slowDirectOnly,
          l.slowDirectOnlyBody,
          PeerConnection.direct,
        ),
      };
      return ChoiceRow(
        key: ValueKey('slow-${rule.name}'),
        title: title,
        body: body,
        route: route,
        selected: view.rule == rule,
        enabled: !lanOnly,
        onTap: () => pick(rule),
      );
    }

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(2, 0, 2, 10),
          child: Text(l.slowLineIntro, style: context.text.bodySmall),
        ),
        Opacity(
          opacity: lanOnly ? 0.5 : 1,
          child: PaperCard(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final (i, rule) in SlowLineRule.values.indexed) ...[
                  if (i > 0) const Divider(indent: 52),
                  option(rule),
                ],
              ],
            ),
          ),
        ),
        if (lanOnly)
          Padding(
            padding: const EdgeInsets.only(top: 8, left: 2),
            child: Text(l.slowLanOnly, style: context.text.bodySmall),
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
    required this.body,
    required this.selected,
    required this.enabled,
    required this.onTap,
    this.route,
    this.tag,
    this.detail,
  });

  final String title;
  final String body;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;
  final PeerConnection? route;

  /// Short status after the title ("Not available yet").
  final String? tag;

  /// Extra line in monospace (the user's own relay address).
  final String? detail;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final muted = !enabled && tag != null;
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
                            color: muted ? c.inkFaint : null,
                          ),
                        ),
                        if (route != null && !muted)
                          RouteGlyph(
                            route!,
                            width: 26,
                            color: selected ? null : c.inkFaint,
                          ),
                        if (tag != null)
                          Container(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 7,
                              vertical: 1,
                            ),
                            decoration: BoxDecoration(
                              border: Border.all(color: c.inkFaint),
                              borderRadius: BorderRadius.circular(4),
                            ),
                            child: Text(tag!, style: context.text.labelSmall),
                          ),
                      ],
                    ),
                    const SizedBox(height: 4),
                    Text(
                      body,
                      style: context.text.bodySmall!.copyWith(
                        color: muted ? c.inkFaint : null,
                      ),
                    ),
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
            ],
          ),
        ),
      ),
    );
  }
}
