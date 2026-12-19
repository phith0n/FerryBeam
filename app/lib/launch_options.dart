import 'package:material_ui/material_ui.dart';

import 'dev/flags.dart';

/// Options read from the command line (Windows) or from the `fb_args` intent
/// extra (Android). All are optional; they exist so the app can be put into a
/// known state for demos, screenshots and the autostart entry.
///
/// ```
/// ferrybeam.exe --minimized
/// ferrybeam.exe --locale=zh --theme=dark --tab=1 --shot=C:\out\devices.png
/// adb shell am start -n app.ferrybeam/.MainActivity --es fb_args "--open=diagnostics"
/// ```
class LaunchOptions {
  const LaunchOptions({
    this.minimized = false,
    this.locale,
    this.themeMode,
    this.tab = 0,
    this.open,
    this.shotPath,
    this.shotDelay = const Duration(seconds: 3),
    this.quitAfterShot = false,
    this.script = true,
    this.dataDir,
    this.fakeBackend = false,
    this.deviceName,
    this.logDirectives,
    this.updateUrl,
    this.updateKeyFile,
    this.hooks = const TestHooksOptions(),
  });

  /// Start hidden in the tray (set by the autostart registry entry).
  final bool minimized;

  /// Overrides the language and the theme chosen in the settings (or the
  /// system's); null: as chosen there.
  final Locale? locale;
  final ThemeMode? themeMode;

  /// Page to show first: 0 timeline, 1 devices, 2 settings.
  final int tab;

  /// `diagnostics` opens "Connection diagnostics", `add` the pairing flow.
  final String? open;

  /// Write a PNG of the app's own rendering here after [shotDelay], then
  /// carry on. Captures only FerryBeam's pixels, never the screen.
  final String? shotPath;
  final Duration shotDelay;

  /// Quit once the screenshot is written (scripted screenshot runs).
  final bool quitAfterShot;

  /// Whether the fake backend plays its unattended script.
  final bool script;

  /// `--data-dir=PATH` (or `FERRYBEAM_DATA_DIR`): run a separate node from
  /// this directory. On Windows this also skips the single-instance check
  /// (done natively in `main.cpp`), so two instances can pair on one PC.
  final String? dataDir;

  /// `--backend=fake` (or `FERRYBEAM_BACKEND=fake`): run on the in-memory
  /// [FakeBackend] for demos and screenshots instead of the real core.
  final bool fakeBackend;

  /// `--device-name=NAME`: this device's name on first start (default: the
  /// host name / phone model). Handy when two instances share one PC.
  final String? deviceName;

  /// `--log=iroh=debug,ferrybeam_core=debug`: extra log directives for the
  /// core and iroh. The lines go to logcat on Android and always to
  /// `<data dir>/logs/ferrybeam.log`.
  final String? logDirectives;

  /// `--update-url=URL` and `--update-key-file=PATH` (a PEM public key):
  /// the update check reads this manifest and verifies it with this key
  /// instead of FerryBeam's own. Test builds look for updates only with
  /// both.
  final String? updateUrl;
  final String? updateKeyFile;

  /// Unattended test steps (see `dev/test_hooks.dart`).
  final TestHooksOptions hooks;

  /// Builds without test hooks ([kTestHooks] false) only honour
  /// `--minimized` (the autostart entry) and ignore everything else, including
  /// the environment, so no other program can steer the app through its
  /// command line or (on Android) an intent extra.
  factory LaunchOptions.parse(
    List<String> args, {
    Map<String, String> environment = const {},
  }) {
    if (!kTestHooks) {
      return LaunchOptions(minimized: args.contains('--minimized'));
    }
    return LaunchOptions._parseWithTestOptions(args, environment);
  }

  factory LaunchOptions._parseWithTestOptions(
    List<String> args,
    Map<String, String> environment,
  ) {
    String? value(String name) {
      for (final arg in args) {
        if (arg.startsWith('--$name=')) return arg.substring(name.length + 3);
      }
      return null;
    }

    List<String> values(String name) => [
      for (final arg in args)
        if (arg.startsWith('--$name=')) arg.substring(name.length + 3),
    ];

    String? nonEmpty(String? v) => v == null || v.trim().isEmpty ? null : v;

    final theme = value('theme');
    final locale = value('locale');
    return LaunchOptions(
      minimized: args.contains('--minimized'),
      locale: switch (locale) {
        null => null,
        'zh-Hant' => const Locale.fromSubtags(
          languageCode: 'zh',
          scriptCode: 'Hant',
        ),
        _ => Locale(locale),
      },
      themeMode: switch (theme) {
        'dark' => ThemeMode.dark,
        'light' => ThemeMode.light,
        'system' => ThemeMode.system,
        _ => null,
      },
      tab: (int.tryParse(value('tab') ?? '') ?? 0).clamp(0, 2),
      open: value('open'),
      shotPath: value('shot'),
      shotDelay: Duration(
        milliseconds: int.tryParse(value('shot-delay-ms') ?? '') ?? 3000,
      ),
      quitAfterShot: args.contains('--quit-after-shot'),
      script: value('script') != 'off',
      dataDir: nonEmpty(value('data-dir') ?? environment['FERRYBEAM_DATA_DIR']),
      fakeBackend:
          (value('backend') ?? environment['FERRYBEAM_BACKEND']) == 'fake',
      deviceName: nonEmpty(value('device-name')),
      logDirectives: nonEmpty(value('log')),
      updateUrl: nonEmpty(value('update-url')),
      updateKeyFile: nonEmpty(value('update-key-file')),
      hooks: TestHooksOptions(
        autoAccept: args.contains('--auto-accept'),
        autoDownload: args.contains('--auto-download'),
        updateNow: args.contains('--update-now'),
        ticketOut: value('ticket-out'),
        join: value('join'),
        sendText: value('send-text'),
        sendTo: nonEmpty(value('send-to')),
        sendFiles: values('send-file'),
        sendGenerated: values('send-generated'),
        log: value('test-log'),
        shotDir: value('shot-dir'),
        autostart: value('autostart'),
        logTimeline: args.contains('--log-timeline'),
        removePeerAfter: int.tryParse(value('remove-peer-after') ?? ''),
        policy: value('policy'),
        sendDelay: int.tryParse(value('send-delay') ?? '') ?? 0,
        sendRounds: int.tryParse(value('send-rounds') ?? '') ?? 1,
        sendInterval: int.tryParse(value('send-interval') ?? '') ?? 0,
        saveReceivedTo: nonEmpty(value('save-received-to')),
        openReceived: values('open-received'),
        dialogChoices: {
          for (final v in values('dialog-choice'))
            if (v.lastIndexOf('=') > 0)
              v.substring(0, v.lastIndexOf('=')): v.substring(
                v.lastIndexOf('=') + 1,
              ),
        },
        resetAfterDownloads: int.tryParse(value('reset-after-downloads') ?? ''),
      ),
    );
  }
}

/// Steps for unattended end-to-end runs (two Windows instances, or Windows
/// and a phone driven over adb). None of them is on by default.
class TestHooksOptions {
  const TestHooksOptions({
    this.autoAccept = false,
    this.autoDownload = false,
    this.updateNow = false,
    this.ticketOut,
    this.join,
    this.sendText,
    this.sendTo,
    this.sendFiles = const [],
    this.sendGenerated = const [],
    this.log,
    this.shotDir,
    this.autostart,
    this.logTimeline = false,
    this.removePeerAfter,
    this.policy,
    this.sendDelay = 0,
    this.sendRounds = 1,
    this.sendInterval = 0,
    this.saveReceivedTo,
    this.openReceived = const [],
    this.dialogChoices = const {},
    this.resetAfterDownloads,
  });

  /// `--save-received-to=DIR`: every finished download is saved the way
  /// "Save as..." does (`FileActions.save`: native copy, "from the Internet"
  /// mark, recorded as exported), with DIR\<name> standing in for the
  /// place the user would pick in the dialog.
  final String? saveReceivedTo;

  /// `--open-received=NAME` (repeatable): when NAME has finished
  /// downloading, open it the way a tap does (`FileActions.open`).
  final List<String> openReceived;

  /// `--dialog-choice=NAME=reveal|save|cancel|free|keep` (repeatable): how
  /// to answer a dialog the two steps above leave open for the file NAME
  /// (the program warning, "no app for this file", or "delete FerryBeam's
  /// copy?" after saving a big file), after its screenshot. Without one
  /// the dialog stays open.
  final Map<String, String> dialogChoices;

  /// `--reset-after-downloads=N`: after N finished downloads (and the steps
  /// above; 0: right after start), start over as a new device the way the recovery screen does
  /// (`AppController.resetDataAndRestart`) and log what is left of the
  /// received files.
  final int? resetAfterDownloads;

  /// Seconds to stay idle after a member connects before the first
  /// `--send-file` round; further rounds wait [sendInterval] seconds each.
  /// Used to look for path changes on an idle connection.
  final int sendDelay;
  final int sendRounds;
  final int sendInterval;

  /// `default` / `direct_only` / `offline`: set the relay policy at start
  /// (persisted, like the settings page does).
  final String? policy;

  /// Log every new timeline entry (also the ones this device sends, e.g.
  /// from the share sheet).
  final bool logTimeline;

  /// `--remove-peer-after=S`: S seconds after another member connects,
  /// remove it the way the devices page does.
  final int? removePeerAfter;

  /// `on` / `off`: switch the Windows autostart entry the way the settings
  /// switch does, then log what the registry reports.
  final String? autostart;

  /// Accept every pairing request after the dialog has been on screen for a
  /// moment. Only honoured together with `--data-dir`, so a normal
  /// installation never auto-accepts.
  final bool autoAccept;

  /// Download every file that arrives, answering relay questions with "yes".
  final bool autoDownload;

  /// `--update-now`: as soon as the update check finds a newer version,
  /// start the update the way "Update" on the banner does.
  final bool updateNow;

  /// Write a fresh pairing ticket to this file.
  final String? ticketOut;

  /// Join with this ticket (or `@path` to read it from a file).
  final String? join;

  /// Sent once another member is connected.
  final String? sendText;

  /// `--send-to=NAME|ID`: what `--send-text` / `--send-file` /
  /// `--send-generated` send goes to this device only (its name, or its id
  /// or the start of it); without it, to all devices.
  final String? sendTo;
  final List<String> sendFiles;

  /// `NAME:MiB:SEED`: generate a deterministic test file in the temp
  /// directory (see `dev/test_file.dart`) and send it like `--send-file`.
  final List<String> sendGenerated;

  /// Append `FB_TEST` lines here as well as to the debug console.
  final String? log;

  /// Write milestone screenshots here.
  final String? shotDir;

  bool get any =>
      autoAccept ||
      autoDownload ||
      updateNow ||
      ticketOut != null ||
      join != null ||
      sendText != null ||
      sendFiles.isNotEmpty ||
      sendGenerated.isNotEmpty ||
      log != null ||
      shotDir != null ||
      autostart != null ||
      policy != null ||
      logTimeline ||
      removePeerAfter != null ||
      saveReceivedTo != null ||
      openReceived.isNotEmpty ||
      resetAfterDownloads != null;
}
