import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../backend/connection_choice.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/platform_services.dart' show UpdateMode;
import '../../state/app_controller.dart';
import '../../theme/theme.dart';
import '../../version.dart';
import '../devices/remove_device.dart';
import '../format.dart';
import '../scope.dart';
import '../update_notes.dart';
import '../widgets/adaptive.dart';
import '../widgets/page_frame.dart';
import 'connection_settings.dart';
import 'plus_page.dart';
import 'storage_section.dart';

/// The settings page: how the app behaves on this device, in everyday
/// words. Nothing here can stop things from arriving; how devices connect
/// and which servers they use is one row away, under "Advanced settings".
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
    final self = app.circle?.self;
    final prefs = app.uiPrefs;
    final linux = defaultTargetPlatform == TargetPlatform.linux;

    // "Messages": Enter and the notification switch on computers (a phone
    // has the system's own switch for notifications), the content of
    // notifications on computers and Android (on iPhone the system's
    // preview setting does this).
    final messageRows = <Widget>[
      if (platform.isDesktop)
        SettingRow(
          key: const ValueKey('enter-sends-row'),
          title: l.settingsEnterSends,
          subtitle: prefs.enterSends
              ? l.settingsEnterSendsOn
              : l.settingsEnterSendsOff(
                  platform.isMacOS ? '⌘+Enter' : 'Ctrl+Enter',
                ),
          trailing: FbSwitch(
            key: const ValueKey('enter-sends'),
            value: prefs.enterSends,
            onChanged: (value) =>
                app.setUiPrefs(prefs.copyWith(enterSends: value)),
          ),
        ),
      if (platform.isDesktop)
        SettingRow(
          key: const ValueKey('notify-messages-row'),
          title: l.settingsNotifyMessages,
          subtitle: prefs.notifyMessages
              ? l.settingsNotifyMessagesOn
              : l.settingsNotifyMessagesOff,
          trailing: FbSwitch(
            key: const ValueKey('notify-messages'),
            value: prefs.notifyMessages,
            onChanged: (value) =>
                app.setUiPrefs(prefs.copyWith(notifyMessages: value)),
          ),
        ),
      if (platform.isDesktop || platform.isAndroid)
        SettingRow(
          key: const ValueKey('notification-content-row'),
          title: l.settingsNotificationContent,
          subtitle: prefs.notificationContent
              ? l.settingsNotificationContentOn
              : l.settingsNotificationContentOff,
          trailing: FbSwitch(
            key: const ValueKey('notification-content'),
            value: prefs.notificationContent,
            // Nothing to show content in while there are no notifications.
            onChanged: platform.isDesktop && !prefs.notifyMessages
                ? null
                : (value) => app.setUiPrefs(
                    prefs.copyWith(notificationContent: value),
                  ),
          ),
        ),
    ];

    return PageFrame(
      title: l.navSettings,
      children: [
        SectionLabel(l.thisDevice),
        PaperCard(
          child: Column(
            children: [
              SettingRow(
                key: const ValueKey('device-name-row'),
                title: l.settingsDeviceName,
                subtitle: self?.device.name ?? '',
                onTap: self == null
                    ? null
                    : () => renameThisDevice(context, self),
                trailing: Icon(Icons.chevron_right_rounded, color: c.inkFaint),
              ),
              if (platform.isDesktop) ...[
                const Divider(indent: 16),
                SettingRow(
                  title: platform.isMacOS
                      ? l.settingsAutostartMac
                      : linux
                      ? l.settingsAutostartLinux
                      : l.settingsAutostart,
                  // Where FerryBeam waits without a window: the menu bar on
                  // a Mac, the tray (notification area) on Windows. Linux
                  // names no place: without a tray host (stock GNOME) the
                  // runner starts minimized instead.
                  subtitle: platform.isMacOS
                      ? l.settingsAutostartHintMac
                      : linux
                      ? l.settingsAutostartHintLinux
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
              ],
            ],
          ),
        ),
        const SizedBox(height: 24),
        SectionLabel(l.settingsFilesSection),
        PaperCard(
          child: Column(
            children: [
              _autoDownloadSetting(),
              const Divider(indent: 16),
              _slowFilesSetting(),
            ],
          ),
        ),
        const SizedBox(height: 24),
        SectionLabel(l.settingsStorageSection),
        const StorageSection(),
        if (messageRows.isNotEmpty) ...[
          const SizedBox(height: 24),
          SectionLabel(l.settingsMessagesSection),
          PaperCard(
            child: Column(
              children: [
                for (final (i, row) in messageRows.indexed) ...[
                  if (i > 0) const Divider(indent: 16),
                  row,
                ],
              ],
            ),
          ),
        ],
        const SizedBox(height: 24),
        SectionLabel(l.settingsAppearanceSection),
        PaperCard(
          child: Column(
            children: [
              _themeSetting(),
              const Divider(indent: 16),
              _languageSetting(),
            ],
          ),
        ),
        if (PlusAccess.of(context) != PlusAccess.hidden) ...[
          const SizedBox(height: 24),
          PaperCard(
            child: SettingRow(
              key: const ValueKey('open-plus'),
              title: plusName,
              subtitle: plusStatus(context),
              onTap: () => PlusPage.open(context),
              trailing: Icon(Icons.chevron_right_rounded, color: c.inkFaint),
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
                if (!app.advancedIsDefault)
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
                key: const ValueKey('about-version'),
                title: 'FerryBeam',
                subtitle: l.settingsVersion(appVersion),
              ),
              if (app.updates case final updates? when updates.supported) ...[
                const Divider(indent: 16),
                _UpdateRow(updates: updates),
              ],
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

/// Under About, where there are updates: "Check for updates" and what it
/// found, or the newer version with the button that gets it (and how far
/// it is while it downloads and installs), and "What’s new" under it when
/// the version has notes. Stays after the banner is closed.
class _UpdateRow extends StatelessWidget {
  const _UpdateRow({required this.updates});

  final UpdateController updates;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final update = updates.offered;
    // Also an important update only remembered from the last run.
    final version = updates.offeredVersion;
    final phase = updates.phase;
    if (version == null) {
      final checking = phase == UpdatePhase.checking;
      return SettingRow(
        key: const ValueKey('update-check-row'),
        title: l.updateCheck,
        subtitle: checking
            ? l.updateChecking
            : switch (updates.lastCheck) {
                UpdateCheckResult.upToDate => l.updateUpToDate,
                UpdateCheckResult.failed => l.updateCheckFailed,
                UpdateCheckResult.none => null,
              },
        onTap: checking ? null : updates.checkNow,
        trailing: checking ? FbSpinner(size: 16, color: c.inkSoft) : null,
      );
    }
    final busy =
        phase == UpdatePhase.downloading ||
        phase == UpdatePhase.installing ||
        phase == UpdatePhase.checking;
    final checkFailed =
        update == null && updates.lastCheck == UpdateCheckResult.failed;
    final notes = update == null ? null : updateNotesFor(context, update);
    final row = SettingRow(
      key: const ValueKey('update-available-row'),
      title: l.updateAvailable(version),
      subtitle: switch (phase) {
        UpdatePhase.downloading => l.updateDownloading(
          ((updates.progress ?? 0) * 100).floor(),
        ),
        UpdatePhase.installing => l.updateInstalling,
        UpdatePhase.failed => l.updateFailed,
        UpdatePhase.checking => l.updateChecking,
        UpdatePhase.idle => checkFailed ? l.updateCheckFailed : null,
      },
      trailing: busy
          ? FbSpinner(size: 16, color: c.inkSoft)
          : TextButton(
              key: const ValueKey('update-about-action'),
              onPressed: updates.startUpdate,
              child: Text(
                phase == UpdatePhase.failed || checkFailed
                    ? l.retry
                    : updates.mode == UpdateMode.download
                    ? l.download
                    : l.updateInstall,
              ),
            ),
    );
    if (notes == null) return row;
    return Column(
      children: [
        row,
        const Divider(indent: 16),
        SettingRow(
          key: const ValueKey('update-notes-row'),
          title: l.updateNotes,
          onTap: () => showUpdateNotes(context, update!.version, notes),
          trailing: Icon(Icons.chevron_right_rounded, color: c.inkFaint),
        ),
      ],
    );
  }
}

// ------------------------------------------------------------------- files

const _mb = 1024 * 1024;
const _unlimited = -1;
const _autoDownloadChoices = [0, 20 * _mb, 100 * _mb, 1024 * _mb, _unlimited];

/// "Download automatically": up to which size files download by
/// themselves.
Widget _autoDownloadSetting() => ChoiceSetting<int>(
  id: 'auto-download',
  title: (l) => l.settingsAutoDownload,
  choices: _autoDownloadChoices,
  // Bytes; null in the settings means no limit.
  current: (app) => app.settings?.autoDownloadLimit ?? _unlimited,
  label: (l, choice) => switch (choice) {
    0 => l.autoDownloadNever,
    _unlimited => l.autoDownloadAlways,
    _ => l.autoDownloadUpTo(formatBytes(choice)),
  },
  keyOf: (choice) => '$choice',
  hint: (l, app, choice) => switch (choice) {
    0 => l.settingsAutoDownloadHintNever,
    _unlimited => l.settingsAutoDownloadHintAll,
    _ => l.settingsAutoDownloadHint,
  },
  onChanged: (app, choice) {
    final settings = app.settings;
    if (settings == null) return;
    app.updateSettings(
      choice == _unlimited
          ? settings.copyWith(clearAutoDownloadLimit: true)
          : settings.copyWith(autoDownloadLimit: choice),
    );
  },
);

/// A size as the user picks it: whole gigabytes and megabytes without
/// decimals ("10 MB", not "10.0 MB").
String _roundSize(int bytes) => bytes > 0 && bytes % (1024 * _mb) == 0
    ? '${bytes ~/ (1024 * _mb)} GB'
    : bytes % _mb == 0
    ? '${bytes ~/ _mb} MB'
    : formatBytes(bytes);

/// "When the connection is slow" (the core's `slow_files`, a rule of the
/// receiving device): ask above a size (10 MB by default), never ask, or
/// always wait for a fast connection. A slow connection is the relay or
/// Bluetooth, which this page does not name.
Widget _slowFilesSetting() => ChoiceSetting<SlowFiles>(
  id: 'slow-files',
  title: (l) => l.slowFilesTitle,
  choices: [
    for (final stop in slowLimitStops)
      stop == null ? const SlowFiles.unlimited() : SlowFiles.askAbove(stop),
    const SlowFiles.never(),
  ],
  current: (app) => app.connection?.slowFiles ?? SlowFiles.standard,
  label: (l, rule) => rule.never
      ? l.slowFilesWait
      : rule.limit == null
      ? l.slowFilesAlways
      : l.slowFilesAsk(_roundSize(rule.limit!)),
  keyOf: (rule) => rule.never
      ? 'never'
      : rule.limit == null
      ? 'unlimited'
      : 'ask-${rule.limit}',
  hint: (l, app, rule) => rule.never
      ? l.slowFilesWaitHint
      : rule.limit == null
      ? l.slowFilesAlwaysHint
      : l.slowFilesAskHint,
  // The largest file a shared relay carries at all, whatever the rule.
  note: (l, app, rule) {
    final cap = app.relayCapBytes;
    return cap == null || rule.never ? null : l.slowFilesCap(_roundSize(cap));
  },
  onChanged: (app, rule) {
    final view = app.connection;
    if (view == null || rule == view.slowFiles) return;
    app.updateConnection(server: view.server, slowFiles: rule);
  },
);

// -------------------------------------------------------------- appearance

Widget _themeSetting() => ChoiceSetting<ThemeChoice>(
  id: 'theme',
  title: (l) => l.settingsTheme,
  choices: ThemeChoice.values,
  current: (app) => app.uiPrefs.theme,
  label: (l, choice) => switch (choice) {
    ThemeChoice.system => l.followSystem,
    ThemeChoice.light => l.themeLight,
    ThemeChoice.dark => l.themeDark,
  },
  keyOf: (choice) => choice.name,
  onChanged: (app, choice) =>
      app.setUiPrefs(app.uiPrefs.copyWith(theme: choice)),
);

Widget _languageSetting() => ChoiceSetting<LanguageChoice>(
  id: 'language',
  title: (l) => l.settingsLanguage,
  // The display order; the enum's order is the order languages were added.
  choices: const [
    LanguageChoice.system,
    LanguageChoice.zh,
    LanguageChoice.zhHant,
    LanguageChoice.en,
    LanguageChoice.ja,
  ],
  current: (app) => app.uiPrefs.language,
  // Each language in its own words.
  label: (l, choice) => switch (choice) {
    LanguageChoice.system => l.followSystem,
    LanguageChoice.zh => '简体中文',
    LanguageChoice.zhHant => '繁體中文',
    LanguageChoice.en => 'English',
    LanguageChoice.ja => '日本語',
  },
  keyOf: (choice) => choice.name,
  onChanged: (app, choice) =>
      app.setUiPrefs(app.uiPrefs.copyWith(language: choice)),
);

// ------------------------------------------------------------ choice rows

/// A setting with a few fixed answers: a menu button on computers and
/// Android; on iPhone, as in the phone's own Settings, the row shows the
/// current answer and opens a list with a checkmark.
///
/// Its texts are functions of [L10n] and its value is read from the
/// [AppController] each time, so the list page follows a change of language
/// or of the value at once. Keys: `<id>-row`, `<id>-menu` (the button) and
/// `<id>-<keyOf(choice)>` (an answer, in the menu or the list).
class ChoiceSetting<T> extends StatelessWidget {
  const ChoiceSetting({
    super.key,
    required this.id,
    required this.title,
    required this.choices,
    required this.current,
    required this.label,
    required this.keyOf,
    required this.onChanged,
    this.hint,
    this.note,
  });

  final String id;
  final String Function(L10n l) title;
  final List<T> choices;
  final T Function(AppController app) current;
  final String Function(L10n l, T choice) label;
  final String Function(T choice) keyOf;
  final void Function(AppController app, T choice) onChanged;

  /// What the current answer means, under the title.
  final String? Function(L10n l, AppController app, T choice)? hint;

  /// A line that holds whatever the answer (under the list on iPhone).
  final String? Function(L10n l, AppController app, T choice)? note;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final value = current(app);
    final explain = hint?.call(l, app, value);
    if (!useCupertino(context)) {
      final extra = note?.call(l, app, value);
      return SettingRow(
        key: ValueKey('$id-row'),
        fullWidthHintOnNarrow: true,
        title: title(l),
        subtitle: [?explain, ?extra].join('\n').nullIfEmpty,
        trailing: _ChoiceMenu<T>(setting: this, value: value),
      );
    }
    return SettingRow(
      key: ValueKey('$id-row'),
      fullWidthHintOnNarrow: true,
      title: title(l),
      subtitle: explain,
      onTap: () => Navigator.of(context).push(
        MaterialPageRoute<void>(builder: (_) => _ChoicePage<T>(setting: this)),
      ),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            label(l, value),
            style: context.text.bodyMedium!.copyWith(color: c.inkSoft),
          ),
          Icon(Icons.chevron_right_rounded, color: c.inkFaint),
        ],
      ),
    );
  }
}

extension on String {
  String? get nullIfEmpty => isEmpty ? null : this;
}

/// iPhone: the answers as a checkmark list.
class _ChoicePage<T> extends StatelessWidget {
  const _ChoicePage({required this.setting});

  final ChoiceSetting<T> setting;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final s = setting;
    final value = s.current(app);
    final explain = s.hint?.call(l, app, value);
    final extra = s.note?.call(l, app, value);
    return SubPage(
      title: s.title(l),
      children: [
        if (explain != null)
          Padding(
            padding: const EdgeInsets.fromLTRB(2, 0, 2, 10),
            child: Text(explain, style: context.text.bodySmall),
          ),
        PaperCard(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (i, choice) in s.choices.indexed) ...[
                if (i > 0) const Divider(indent: 16),
                ChoiceRow(
                  key: ValueKey('${s.id}-${s.keyOf(choice)}'),
                  title: s.label(l, choice),
                  selected: value == choice,
                  enabled: true,
                  onTap: () => s.onChanged(app, choice),
                ),
              ],
            ],
          ),
        ),
        if (extra != null)
          Padding(
            padding: const EdgeInsets.only(top: 8, left: 2),
            child: Text(extra, style: context.text.bodySmall),
          ),
      ],
    );
  }
}

class _ChoiceMenu<T> extends StatelessWidget {
  const _ChoiceMenu({required this.setting, required this.value});

  final ChoiceSetting<T> setting;
  final T value;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final s = setting;
    final app = AppScope.read(context);
    return PopupMenuButton<T>(
      key: ValueKey('${s.id}-menu'),
      tooltip: s.title(l),
      popUpAnimationStyle: AnimationStyle.noAnimation,
      onSelected: (choice) => s.onChanged(app, choice),
      itemBuilder: (context) => [
        for (final choice in s.choices)
          PopupMenuItem(
            key: ValueKey('${s.id}-${s.keyOf(choice)}'),
            value: choice,
            height: 40,
            child: Text(s.label(l, choice)),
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
              Text(s.label(l, value), style: context.text.labelMedium),
              const SizedBox(width: 2),
              Icon(Icons.arrow_drop_down_rounded, color: c.inkSoft),
            ],
          ),
        ),
      ),
    );
  }
}
