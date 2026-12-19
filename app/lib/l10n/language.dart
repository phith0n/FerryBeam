import 'package:material_ui/material_ui.dart';

import 'gen/l10n.dart';

/// The app's locale resolution ([MaterialApp.localeListResolutionCallback]):
/// the first of the system's languages that the app has, else the first of
/// [supported] (English). A region plays no part except in telling the two
/// Chinese apart: Chinese with the `Hant` script, or without a script in
/// Taiwan, Hong Kong or Macau (as Windows and Linux report it), is
/// Traditional; any other Chinese is Simplified.
Locale resolveLocales(List<Locale>? preferred, Iterable<Locale> supported) {
  for (final locale in preferred ?? const <Locale>[]) {
    final Locale wanted;
    if (locale.languageCode != 'zh') {
      wanted = Locale(locale.languageCode);
    } else if (locale.scriptCode == 'Hant' ||
        (locale.scriptCode == null &&
            const {'TW', 'HK', 'MO'}.contains(locale.countryCode))) {
      wanted = const Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant');
    } else {
      wanted = const Locale('zh');
    }
    if (supported.contains(wanted)) return wanted;
  }
  return supported.first;
}

/// The language the app shows for [locale] (null: the system's languages),
/// resolved as the app resolves it: `en`, `zh` (Simplified Chinese),
/// `zh-hant` (Traditional Chinese) or `ja`, the names release notes are
/// keyed by.
String shownLanguage(Locale? locale) {
  final shown = resolveLocales(
    locale != null
        ? [locale]
        : WidgetsBinding.instance.platformDispatcher.locales,
    L10n.supportedLocales,
  );
  return shown.scriptCode == 'Hant' ? 'zh-hant' : shown.languageCode;
}
