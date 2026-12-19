import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/page_frame.dart';
import '../widgets/route_glyph.dart';

const appVersion = '0.1.0';

class SettingsPage extends StatefulWidget {
  const SettingsPage({super.key, this.diagnosticsBuilder});

  /// Builds the toolchain self-check page. Null hides the entry (tests, and
  /// builds without the Rust library).
  final WidgetBuilder? diagnosticsBuilder;

  @override
  State<SettingsPage> createState() => _SettingsPageState();
}

class _SettingsPageState extends State<SettingsPage> {
  bool? _autostart;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final platform = AppScope.platformOf(context);
    if (_autostart == null && platform.isDesktop) {
      platform.autostartEnabled().then((value) {
        if (mounted) setState(() => _autostart = value);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final platform = AppScope.platformOf(context);
    final settings = app.settings;
    if (settings == null) return const SizedBox.shrink();

    return PageFrame(
      title: l.navSettings,
      children: [
        SectionLabel(l.settingsRelaySection),
        PaperCard(
          child: Column(
            children: [
              for (final (i, policy) in RelayPolicy.values.indexed) ...[
                if (i > 0) const Divider(indent: 52),
                _PolicyOption(
                  policy: policy,
                  selected: settings.relayPolicy == policy,
                  onTap: () => app.updateSettings(
                    settings.copyWith(relayPolicy: policy),
                  ),
                ),
              ],
            ],
          ),
        ),
        const SizedBox(height: 24),
        SectionLabel(l.settingsDownloadSection),
        PaperCard(
          child: Column(
            children: [
              _SettingRow(
                title: l.settingsAutoDownload,
                subtitle: l.settingsAutoDownloadHint,
                trailing: _AutoDownloadMenu(
                  value: settings.autoDownloadLimit,
                  onChanged: (limit) => app.updateSettings(
                    limit == null
                        ? settings.copyWith(clearAutoDownloadLimit: true)
                        : settings.copyWith(autoDownloadLimit: limit),
                  ),
                ),
              ),
              const Divider(indent: 16),
              _SettingRow(
                title: l.settingsDownloadDir,
                subtitle: settings.downloadDir,
                subtitleMono: true,
                trailing: platform.isDesktop
                    ? TextButton(
                        onPressed: () async {
                          final dir = await platform.pickDirectory();
                          if (dir != null) {
                            await app.updateSettings(
                              settings.copyWith(downloadDir: dir),
                            );
                          }
                        },
                        child: Text(l.change),
                      )
                    : null,
              ),
            ],
          ),
        ),
        const SizedBox(height: 24),
        SectionLabel(l.settingsServerSection),
        PaperCard(
          child: Column(
            children: [
              _SettingRow(
                title: l.settingsRelayUrl,
                subtitle: settings.relayUrl ?? l.settingsDefault,
                subtitleMono: settings.relayUrl != null,
                trailing: TextButton(
                  onPressed: () => _editUrl(
                    context,
                    title: l.settingsRelayUrl,
                    hint: l.settingsRelayUrlHint,
                    current: settings.relayUrl,
                    onSaved: (url) => app.updateSettings(
                      url == null
                          ? settings.copyWith(clearRelayUrl: true)
                          : settings.copyWith(relayUrl: url),
                    ),
                  ),
                  child: Text(l.change),
                ),
              ),
              const Divider(indent: 16),
              _SettingRow(
                title: l.settingsServerUrl,
                subtitle: settings.serverUrl ?? l.settingsDefault,
                subtitleMono: settings.serverUrl != null,
                trailing: TextButton(
                  onPressed: () => _editUrl(
                    context,
                    title: l.settingsServerUrl,
                    hint: l.settingsServerUrlHint,
                    current: settings.serverUrl,
                    onSaved: (url) => app.updateSettings(
                      url == null
                          ? settings.copyWith(clearServerUrl: true)
                          : settings.copyWith(serverUrl: url),
                    ),
                  ),
                  child: Text(l.change),
                ),
              ),
            ],
          ),
        ),
        if (settings.relayPolicy == RelayPolicy.offline)
          Padding(
            padding: const EdgeInsets.only(top: 8, left: 2),
            child: Text(l.settingsServerUnused, style: context.text.bodySmall),
          ),
        if (platform.isDesktop) ...[
          const SizedBox(height: 24),
          SectionLabel(l.settingsComputerSection),
          PaperCard(
            child: _SettingRow(
              title: l.settingsAutostart,
              subtitle: l.settingsAutostartHint,
              trailing: Switch(
                value: _autostart ?? false,
                onChanged: _autostart == null
                    ? null
                    : (value) async {
                        setState(() => _autostart = value);
                        await platform.setAutostart(value);
                      },
              ),
            ),
          ),
        ],
        const SizedBox(height: 24),
        SectionLabel(l.settingsAboutSection),
        PaperCard(
          child: Column(
            children: [
              _SettingRow(
                title: 'FerryBeam',
                subtitle: l.settingsVersion(appVersion),
              ),
              if (widget.diagnosticsBuilder != null) ...[
                const Divider(indent: 16),
                _SettingRow(
                  title: l.settingsDiagnostics,
                  subtitle: l.settingsDiagnosticsHint,
                  onTap: () => Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: widget.diagnosticsBuilder!,
                    ),
                  ),
                  trailing: Icon(
                    Icons.chevron_right_rounded,
                    color: c.inkFaint,
                  ),
                ),
              ],
              const Divider(indent: 16),
              _SettingRow(
                title: l.settingsLicenses,
                onTap: () => showLicensePage(
                  context: context,
                  applicationName: 'FerryBeam',
                  applicationVersion: appVersion,
                ),
                trailing: Icon(Icons.chevron_right_rounded, color: c.inkFaint),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Future<void> _editUrl(
    BuildContext context, {
    required String title,
    required String hint,
    required String? current,
    required Future<void> Function(String? url) onSaved,
  }) async {
    final result = await showDialog<_UrlResult>(
      context: context,
      builder: (context) =>
          _UrlDialog(title: title, hint: hint, current: current),
    );
    if (result != null) await onSaved(result.url);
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
    return AlertDialog(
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
          TextButton(
            onPressed: () => Navigator.pop(context, const _UrlResult(null)),
            child: Text(l.settingsUseDefault),
          ),
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(l.cancel),
        ),
        FilledButton(onPressed: _save, child: Text(l.save)),
      ],
    );
  }
}

class _PolicyOption extends StatelessWidget {
  const _PolicyOption({
    required this.policy,
    required this.selected,
    required this.onTap,
  });

  final RelayPolicy policy;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final (title, body, route) = switch (policy) {
      RelayPolicy.standard => (
        l.policyStandard,
        l.policyStandardBody,
        PeerConnection.relay,
      ),
      RelayPolicy.directOnly => (
        l.policyDirectOnly,
        l.policyDirectOnlyBody,
        PeerConnection.direct,
      ),
      RelayPolicy.offline => (
        l.policyOffline,
        l.policyOfflineBody,
        PeerConnection.offline,
      ),
    };
    return Semantics(
      inMutuallyExclusiveGroup: true,
      checked: selected,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Padding(
                padding: const EdgeInsets.only(top: 1),
                child: _RadioDot(selected: selected),
              ),
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Flexible(
                          child: Text(
                            title,
                            style: context.text.titleSmall!.copyWith(
                              fontSize: 15,
                            ),
                          ),
                        ),
                        const SizedBox(width: 10),
                        RouteGlyph(
                          route,
                          width: 26,
                          color: selected ? null : c.inkFaint,
                        ),
                      ],
                    ),
                    const SizedBox(height: 4),
                    Text(body, style: context.text.bodySmall),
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

class _RadioDot extends StatelessWidget {
  const _RadioDot({required this.selected});

  final bool selected;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return Container(
      width: 20,
      height: 20,
      decoration: BoxDecoration(
        shape: BoxShape.circle,
        border: Border.all(
          color: selected ? c.ink : c.inkFaint,
          width: selected ? 6 : 1.5,
        ),
      ),
    );
  }
}

class _SettingRow extends StatelessWidget {
  const _SettingRow({
    required this.title,
    this.subtitle,
    this.subtitleMono = false,
    this.trailing,
    this.onTap,
  });

  final String title;
  final String? subtitle;
  final bool subtitleMono;
  final Widget? trailing;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    final row = Padding(
      padding: const EdgeInsets.fromLTRB(16, 12, 10, 12),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: context.text.titleSmall!.copyWith(fontSize: 15),
                ),
                if (subtitle != null) ...[
                  const SizedBox(height: 3),
                  Text(
                    subtitle!,
                    style: subtitleMono
                        ? FbType.monoStyle(12.5, color: c.inkSoft)
                        : context.text.bodySmall,
                  ),
                ],
              ],
            ),
          ),
          if (trailing != null) ...[const SizedBox(width: 12), trailing!],
        ],
      ),
    );
    return onTap == null ? row : InkWell(onTap: onTap, child: row);
  }
}

class _AutoDownloadMenu extends StatelessWidget {
  const _AutoDownloadMenu({required this.value, required this.onChanged});

  /// Bytes; null means no limit.
  final int? value;
  final ValueChanged<int?> onChanged;

  static const _mb = 1024 * 1024;
  static const _unlimited = -1;
  static const _choices = [0, 20 * _mb, 100 * _mb, 1024 * _mb, _unlimited];

  String _label(L10n l, int choice) => switch (choice) {
    0 => l.autoDownloadNever,
    _unlimited => l.autoDownloadAlways,
    _ => l.autoDownloadUpTo(formatBytes(choice)),
  };

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final current = value ?? _unlimited;
    return PopupMenuButton<int>(
      tooltip: l.settingsAutoDownload,
      onSelected: (choice) => onChanged(choice == _unlimited ? null : choice),
      itemBuilder: (context) => [
        for (final choice in _choices)
          PopupMenuItem(
            value: choice,
            height: 40,
            child: Text(_label(l, choice)),
          ),
      ],
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 8, 6, 8),
        decoration: BoxDecoration(
          border: Border.all(color: c.line),
          borderRadius: BorderRadius.circular(FbShape.control),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              _choices.contains(current)
                  ? _label(l, current)
                  : l.autoDownloadUpTo(formatBytes(current)),
              style: context.text.labelMedium,
            ),
            const SizedBox(width: 2),
            Icon(Icons.arrow_drop_down_rounded, color: c.inkSoft),
          ],
        ),
      ),
    );
  }
}
