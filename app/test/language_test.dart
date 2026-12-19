import 'package:ferrybeam/app.dart';
import 'package:ferrybeam/l10n/gen/l10n.dart';
import 'package:ferrybeam/l10n/language.dart';
import 'package:ferrybeam/state/ui_prefs.dart';
import 'package:ferrybeam/ui/format.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  const hans = Locale('zh');
  const hant = Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant');

  Locale resolve(List<Locale> system) =>
      resolveLocales(system, L10n.supportedLocales);

  group('following the system', () {
    for (final (system, shown) in [
      // Windows and Linux: no script.
      (const [Locale('zh', 'TW')], hant),
      (const [Locale('zh', 'HK')], hant),
      (const [Locale('zh', 'MO')], hant),
      // iOS and Android: with the script.
      (
        const [Locale.fromSubtags(languageCode: 'zh', scriptCode: 'Hant')],
        hant,
      ),
      (
        const [
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hant',
            countryCode: 'HK',
          ),
        ],
        hant,
      ),
      (
        const [
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hant',
            countryCode: 'CN',
          ),
        ],
        hant,
      ),
      (const [Locale('zh', 'CN')], hans),
      (const [Locale('zh', 'SG')], hans),
      (const [Locale('zh')], hans),
      // A chosen script wins over the region.
      (
        const [
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hans',
            countryCode: 'TW',
          ),
        ],
        hans,
      ),
      (const [Locale('zh', 'TW'), Locale('en')], hant),
      (const [Locale('en', 'US'), Locale('zh', 'TW')], const Locale('en')),
      (const [Locale('fr'), Locale('zh', 'HK')], hant),
      (const [Locale('ja', 'JP')], const Locale('ja')),
      // Both Chinese in the list: the first one wins.
      (const [Locale('zh', 'CN'), Locale('zh', 'TW')], hans),
      (
        const [
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hans',
            countryCode: 'CN',
          ),
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hant',
            countryCode: 'TW',
          ),
        ],
        hans,
      ),
      (const [Locale('zh', 'TW'), Locale('zh', 'CN')], hant),
      (
        const [
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hant',
            countryCode: 'TW',
          ),
          Locale.fromSubtags(
            languageCode: 'zh',
            scriptCode: 'Hans',
            countryCode: 'CN',
          ),
        ],
        hant,
      ),
      (const [Locale('fr'), Locale('zh', 'CN'), Locale('zh', 'TW')], hans),
      // The first language the app has wins, with or without a region.
      (
        const [Locale('fr'), Locale('en', 'US'), Locale('zh', 'CN')],
        const Locale('en'),
      ),
      (
        const [Locale('fr'), Locale('en', 'US'), Locale('ja')],
        const Locale('en'),
      ),
      (const [Locale('fr'), Locale('de', 'DE')], const Locale('en')),
    ]) {
      test('$system shows $shown', () {
        expect(resolve(system), shown);
      });
    }

    test('no languages at all: English', () {
      expect(resolveLocales(null, L10n.supportedLocales), const Locale('en'));
      expect(
        resolveLocales(const [], L10n.supportedLocales),
        const Locale('en'),
      );
    });
  });

  test('an explicit choice shows that language', () {
    for (final (choice, shown) in [
      (LanguageChoice.zh, hans),
      (LanguageChoice.zhHant, hant),
      (LanguageChoice.en, const Locale('en')),
      (LanguageChoice.ja, const Locale('ja')),
    ]) {
      // As the app resolves a set locale: that locale alone.
      expect(resolve([localeOf(choice)!]), shown, reason: '$choice');
    }
    expect(localeOf(LanguageChoice.system), isNull);
  });

  test('the shown language names Simplified and Traditional apart', () {
    expect(shownLanguage(hans), 'zh');
    expect(shownLanguage(hant), 'zh-hant');
    expect(shownLanguage(const Locale('zh', 'TW')), 'zh-hant');
    expect(shownLanguage(const Locale('zh', 'SG')), 'zh');
    expect(shownLanguage(const Locale('en')), 'en');
    expect(shownLanguage(const Locale('ja')), 'ja');
  });

  testWidgets('Traditional Chinese dates use Traditional weekdays', (
    tester,
  ) async {
    // Material's delegate loads the date data, as in the app.
    late String tag;
    await tester.pumpWidget(
      MaterialApp(
        locale: hant,
        supportedLocales: L10n.supportedLocales,
        localizationsDelegates: const [
          L10n.delegate,
          ...GlobalMaterialLocalizations.delegates,
        ],
        home: Builder(
          builder: (context) {
            tag = Localizations.localeOf(context).toLanguageTag();
            return const SizedBox();
          },
        ),
      ),
    );
    final l = lookupL10n(hant);
    final saturday = DateTime(2026, 12, 19);
    expect(tag, 'zh-Hant');
    expect(formatDay(l, saturday, DateTime(2026, 12, 25), tag), '12月19日 週六');
    expect(formatDay(l, saturday, DateTime(2026, 12, 25), 'zh'), '12月19日周六');
  });

  test('Traditional Chinese has its own strings', () {
    expect(lookupL10n(hant).settingsAppearanceSection, '外觀');
    expect(lookupL10n(hans).settingsAppearanceSection, '外观');
  });
}
