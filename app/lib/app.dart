import 'dart:async';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:material_ui/material_ui.dart';

import 'l10n/gen/l10n.dart';
import 'dev/flags.dart';
import 'launch_options.dart';
import 'platform/app_log.dart';
import 'platform/platform_services.dart';
import 'state/app_controller.dart';
import 'theme/theme.dart';
import 'ui/scope.dart';
import 'ui/shell.dart';

/// The whole app above the backend: theme, languages, and the shell.
///
/// It is handed an [AppController] (which wraps a `FerryBeamBackend`) and a
/// [PlatformServices]; it never constructs either, which is what lets tests
/// and the phase-two `RustBackend` swap them freely.
class FerryBeamApp extends StatefulWidget {
  const FerryBeamApp({
    super.key,
    required this.controller,
    required this.platform,
    this.options = const LaunchOptions(),
  });

  final AppController controller;
  final PlatformServices platform;
  final LaunchOptions options;

  @override
  State<FerryBeamApp> createState() => _FerryBeamAppState();
}

ThemeMode themeModeOf(ThemeChoice choice) => switch (choice) {
  ThemeChoice.system => ThemeMode.system,
  ThemeChoice.light => ThemeMode.light,
  ThemeChoice.dark => ThemeMode.dark,
};

/// Null: the system's language.
Locale? localeOf(LanguageChoice choice) => switch (choice) {
  LanguageChoice.system => null,
  LanguageChoice.zh => const Locale('zh'),
  LanguageChoice.en => const Locale('en'),
  LanguageChoice.ja => const Locale('ja'),
};

/// The language code of what the app shows for [locale] (null: the
/// system's languages), resolved as [MaterialApp] resolves it.
String shownLanguage(Locale? locale) => basicLocaleListResolution(
  locale != null
      ? [locale]
      : WidgetsBinding.instance.platformDispatcher.locales,
  L10n.supportedLocales,
).languageCode;

/// The app's navigator. Test hooks (`dev/test_hooks.dart`) use its context
/// to run the same file actions a tap runs.
final appNavigatorKey = GlobalKey<NavigatorState>();

/// Wraps the whole app; [captureApp] renders it to a PNG.
final _boundary = GlobalKey();

/// Writes the app's current frame to [path] as PNG. Captures only
/// FerryBeam's own pixels, never the screen.
Future<void> captureApp(String path) async {
  final render = _boundary.currentContext?.findRenderObject();
  if (render is! RenderRepaintBoundary) return;
  final ratio = View.of(_boundary.currentContext!).devicePixelRatio;
  final image = await render.toImage(pixelRatio: ratio);
  final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
  image.dispose();
  if (bytes == null) return;
  final file = File(path);
  await file.parent.create(recursive: true);
  await file.writeAsBytes(bytes.buffer.asUint8List(), flush: true);
  debugPrint('FB_SHOT wrote $path');
}

class _FerryBeamAppState extends State<FerryBeamApp>
    with WidgetsBindingObserver {
  /// Back in the foreground: who is really still there is asked at once
  /// (a device may have vanished unseen meanwhile), and whether there is an
  /// update if that was not asked for hours.
  late final AppLifecycleListener _lifecycle = AppLifecycleListener(
    onResume: () {
      if (widget.controller.ready) {
        unawaited(widget.controller.backend.checkPresence().catchError((_) {}));
      }
      widget.controller.updates?.onResumed();
    },
    onStateChange: _logLifecycle,
  );

  /// When the app last went to the background (null: in front).
  DateTime? _backgroundSince;

  /// Background and foreground in the persistent log, so a device's log
  /// shows what the app was doing around a gap or a reconnect. Phones go
  /// to the background through `hidden` to `paused`; desktop windows stop
  /// at `hidden` (minimized, or on another space). `inactive` alone (a
  /// system sheet, focus elsewhere) is not logged.
  void _logLifecycle(AppLifecycleState state) {
    final phone = Platform.isAndroid || Platform.isIOS;
    final background = phone
        ? AppLifecycleState.paused
        : AppLifecycleState.hidden;
    if (state == background && _backgroundSince == null) {
      _backgroundSince = DateTime.now();
      AppLog.info('app in background');
    } else if (state == AppLifecycleState.resumed) {
      final since = _backgroundSince;
      if (since == null) return;
      _backgroundSince = null;
      final away = DateTime.now().difference(since);
      AppLog.info('app in foreground (${away.inSeconds} s in background)');
    } else if (state == AppLifecycleState.detached) {
      AppLog.info('app detached (the engine is stopping)');
    }
  }

  @override
  void initState() {
    super.initState();
    _lifecycle;
    WidgetsBinding.instance.addObserver(this);
    final path = widget.options.shotPath;
    if (kTestHooks && path != null) {
      Future<void>.delayed(widget.options.shotDelay, () async {
        await captureApp(path);
        if (widget.options.quitAfterShot) await widget.platform.quit();
      });
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _lifecycle.dispose();
    super.dispose();
  }

  /// The system's languages changed: when the app shows the system's
  /// language, its fonts follow (see [_build]).
  @override
  void didChangeLocales(List<Locale>? locales) => setState(() {});

  @override
  Widget build(BuildContext context) {
    // Only a change of theme or language rebuilds the app from here.
    return ValueListenableBuilder<UiPrefs>(
      valueListenable: widget.controller.uiPrefsListenable,
      builder: (context, prefs, _) => _build(prefs),
    );
  }

  Widget _build(UiPrefs prefs) {
    // Launch options of test builds (`--theme`, `--locale`) come first.
    final themeMode = widget.options.themeMode ?? themeModeOf(prefs.theme);
    final locale = widget.options.locale ?? localeOf(prefs.language);
    // Before the theme is built: its text styles, and those the pages make
    // with FbType.style, take the shown language's fallback fonts.
    FbType.fallback = FbType.fallbackFor(shownLanguage(locale));
    return RepaintBoundary(
      key: _boundary,
      child: MaterialApp(
        navigatorKey: appNavigatorKey,
        title: 'FerryBeam',
        debugShowCheckedModeBanner: false,
        theme: buildTheme(Brightness.light),
        darkTheme: buildTheme(Brightness.dark),
        themeMode: themeMode,
        locale: locale,
        // material_ui ships its own localisation delegates; the ones gen-l10n
        // lists (from flutter_localizations) serve the legacy
        // `package:flutter/material.dart` widgets and are not enough here.
        localizationsDelegates: const [
          L10n.delegate,
          ...GlobalMaterialLocalizations.delegates,
        ],
        supportedLocales: L10n.supportedLocales,
        // Above the navigator, so dialogs and pushed pages see the scope too.
        builder: (context, child) => AppScope(
          controller: widget.controller,
          platform: widget.platform,
          child: child!,
        ),
        home: AppShell(
          initialTab: widget.options.tab,
          initialOpen: widget.options.open,
        ),
      ),
    );
  }
}
