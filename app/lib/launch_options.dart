import 'package:material_ui/material_ui.dart';

/// Options read from the command line (Windows) or from the `fb_args` intent
/// extra (Android). All are optional; they exist so the app can be put into a
/// known state for demos, screenshots and the autostart entry.
///
/// ```
/// ferrybeam.exe --minimized
/// ferrybeam.exe --locale=zh --theme=dark --tab=1 --shot=C:\out\devices.png
/// adb shell am start -n app.ferrybeam/.MainActivity --es fb_args "--open=probe"
/// ```
class LaunchOptions {
  const LaunchOptions({
    this.minimized = false,
    this.locale,
    this.themeMode = ThemeMode.system,
    this.tab = 0,
    this.open,
    this.shotPath,
    this.shotDelay = const Duration(seconds: 3),
    this.quitAfterShot = false,
    this.script = true,
    this.dataDir,
    this.fakeBackend = false,
    this.deviceName,
    this.hooks = const TestHooksOptions(),
  });

  /// Start hidden in the tray (set by the autostart registry entry).
  final bool minimized;

  /// Overrides the system language.
  final Locale? locale;
  final ThemeMode themeMode;

  /// Page to show first: 0 timeline, 1 devices, 2 settings.
  final int tab;

  /// `probe` opens the connection self-check, `add` the pairing flow.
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
  /// (done natively in `main.cpp`), so two instances can pair on one PC;
  /// downloads then default to `PATH/downloads`.
  final String? dataDir;

  /// `--backend=fake` (or `FERRYBEAM_BACKEND=fake`): run on the in-memory
  /// [FakeBackend] for demos and screenshots instead of the real core.
  final bool fakeBackend;

  /// `--device-name=NAME`: this device's name on first start (default: the
  /// host name / phone model). Handy when two instances share one PC.
  final String? deviceName;

  /// Unattended test steps (see `dev/test_hooks.dart`).
  final TestHooksOptions hooks;

  factory LaunchOptions.parse(
    List<String> args, {
    Map<String, String> environment = const {},
  }) {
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
      locale: locale == null ? null : Locale(locale),
      themeMode: switch (theme) {
        'dark' => ThemeMode.dark,
        'light' => ThemeMode.light,
        _ => ThemeMode.system,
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
      hooks: TestHooksOptions(
        autoAccept: args.contains('--auto-accept'),
        autoDownload: args.contains('--auto-download'),
        ticketOut: value('ticket-out'),
        join: value('join'),
        sendText: value('send-text'),
        sendFiles: values('send-file'),
        log: value('test-log'),
        shotDir: value('shot-dir'),
        autostart: value('autostart'),
        logTimeline: args.contains('--log-timeline'),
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
    this.ticketOut,
    this.join,
    this.sendText,
    this.sendFiles = const [],
    this.log,
    this.shotDir,
    this.autostart,
    this.logTimeline = false,
  });

  /// Log every new timeline entry (also the ones this device sends, e.g.
  /// from the share sheet).
  final bool logTimeline;

  /// `on` / `off`: switch the Windows autostart entry the way the settings
  /// switch does, then log what the registry reports.
  final String? autostart;

  /// Accept every pairing request after the dialog has been on screen for a
  /// moment. Only honoured together with `--data-dir`, so a normal
  /// installation never auto-accepts.
  final bool autoAccept;

  /// Download every file that arrives, answering relay questions with "yes".
  final bool autoDownload;

  /// Write a fresh pairing ticket to this file.
  final String? ticketOut;

  /// Join with this ticket (or `@path` to read it from a file).
  final String? join;

  /// Sent once another member is connected.
  final String? sendText;
  final List<String> sendFiles;

  /// Append `FB_TEST` lines here as well as to the debug console.
  final String? log;

  /// Write milestone screenshots here.
  final String? shotDir;

  bool get any =>
      autoAccept ||
      autoDownload ||
      ticketOut != null ||
      join != null ||
      sendText != null ||
      sendFiles.isNotEmpty ||
      log != null ||
      shotDir != null ||
      autostart != null ||
      logTimeline;
}
