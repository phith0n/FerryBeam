import 'package:material_ui/material_ui.dart';

import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/page_frame.dart';
import 'connection_settings.dart';
import 'storage_section.dart';

const appVersion = '0.1.0';

class SettingsPage extends StatefulWidget {
  const SettingsPage({super.key});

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

    final view = app.connection;
    return PageFrame(
      title: l.navSettings,
      children: [
        SectionLabel(l.settingsDownloadSection),
        PaperCard(
          child: SettingRow(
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
        ),
        const SizedBox(height: 24),
        SectionLabel(l.settingsStorageSection),
        const StorageSection(),
        if (platform.isDesktop) ...[
          const SizedBox(height: 24),
          SectionLabel(l.settingsComputerSection),
          PaperCard(
            child: SettingRow(
              title: l.settingsAutostart,
              // Where FerryBeam waits without a window: the menu bar on a
              // Mac, the tray (notification area) on Windows.
              subtitle: platform.isMacOS
                  ? l.settingsAutostartHintMac
                  : l.settingsAutostartHint,
              trailing: FbSwitch(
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
        // Everything technical is one row away, on its own page; the
        // default needs nothing from the user.
        const SizedBox(height: 24),
        PaperCard(
          child: SettingRow(
            key: const ValueKey('open-advanced'),
            title: l.advancedSettings,
            onTap: () => AdvancedSettingsPage.open(context),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (view != null && !view.isDefault)
                  Text(
                    l.connectionCustom,
                    key: const ValueKey('advanced-custom'),
                    style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
                  ),
                Icon(Icons.chevron_right_rounded, color: c.inkFaint),
              ],
            ),
          ),
        ),
        const SizedBox(height: 24),
        SectionLabel(l.settingsAboutSection),
        PaperCard(
          child: Column(
            children: [
              SettingRow(
                title: 'FerryBeam',
                subtitle: l.settingsVersion(appVersion),
              ),
              const Divider(indent: 16),
              SettingRow(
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
      popUpAnimationStyle: AnimationStyle.noAnimation,
      onSelected: (choice) => onChanged(choice == _unlimited ? null : choice),
      itemBuilder: (context) => [
        for (final choice in _choices)
          PopupMenuItem(
            value: choice,
            height: 40,
            child: Text(_label(l, choice)),
          ),
      ],
      // The menu button's own InkWell has no cursor setting.
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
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
      ),
    );
  }
}
