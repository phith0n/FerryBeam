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

  factory LaunchOptions.parse(List<String> args) {
    String? value(String name) {
      for (final arg in args) {
        if (arg.startsWith('--$name=')) return arg.substring(name.length + 3);
      }
      return null;
    }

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
    );
  }
}
