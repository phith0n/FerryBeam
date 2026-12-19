import 'package:ferrybeam/l10n/language.dart';
import 'package:ferrybeam/theme/tokens.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  const chinese = [
    'Microsoft YaHei UI',
    'PingFang SC',
    'Noto Sans CJK SC',
    'Noto Sans SC',
  ];

  test('Japanese puts the Japanese faces before the Chinese ones', () {
    expect(FbType.fallbackFor('ja'), [
      'Yu Gothic UI',
      'Meiryo UI',
      'Hiragino Sans',
      'Noto Sans CJK JP',
      'Noto Sans JP',
      ...chinese,
    ]);
  });

  test('Traditional Chinese puts the Traditional faces first', () {
    expect(FbType.fallbackFor('zh-hant'), [
      'Microsoft JhengHei UI',
      'PingFang TC',
      'Noto Sans CJK TC',
      'Noto Sans TC',
      ...chinese,
    ]);
  });

  test('every other language keeps the Chinese faces alone', () {
    expect(FbType.fallbackFor('zh'), chinese);
    expect(FbType.fallbackFor('en'), chinese);
  });

  testWidgets('the shown language is resolved as the app resolves it', (
    tester,
  ) async {
    expect(shownLanguage(const Locale('ja', 'JP')), 'ja');
    expect(shownLanguage(const Locale('zh', 'TW')), 'zh-hant');
    expect(shownLanguage(const Locale('zh', 'CN')), 'zh');
    expect(shownLanguage(const Locale('en')), 'en');

    // Null: the system's languages, the first one the app supports.
    tester.platformDispatcher.localesTestValue = const [
      Locale('fr'),
      Locale('ja', 'JP'),
    ];
    addTearDown(tester.platformDispatcher.clearLocalesTestValue);
    expect(shownLanguage(null), 'ja');
  });
}
