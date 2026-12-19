import 'dart:convert';
import 'dart:io';

import 'package:ferrybeam/backend/backend.dart';
import 'package:ferrybeam/backend/fake_backend.dart';
import 'package:ferrybeam/platform/update_service.dart' show UpdateUrgency;
import 'package:ferrybeam/state/app_controller.dart';
import 'package:ferrybeam/version.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  late Directory dir;
  File prefs() => File('${dir.path}${Platform.pathSeparator}ui-prefs.json');

  setUp(() async {
    dir = await Directory.systemTemp.createTemp('fb-ui-prefs-');
  });
  tearDown(() async {
    if (await dir.exists()) await dir.delete(recursive: true);
  });

  test('defaults: the best behaviour without opening the settings', () {
    const p = UiPrefs();
    expect(p.enterSends, isTrue);
    expect(p.notifyMessages, isTrue);
    expect(p.notificationContent, isTrue);
    expect(p.theme, ThemeChoice.system);
    expect(p.language, LanguageChoice.system);
    expect(p.photosAsOriginals, isFalse);
    expect(p.autoUpdateCheck, isTrue);
    expect(p.dismissedUpdate, isNull);
    expect(p.urgentUpdate, isNull);
  });

  test('a file written before update checks (every older field, none of '
      'the new ones) loads: checks on, no banner closed', () {
    prefs().writeAsStringSync(
      jsonEncode({
        'slowLimit': 25 << 20,
        'enterSends': false,
        'notifyMessages': true,
        'notificationContent': true,
        'theme': 'dark',
        'language': 'en',
        'photosAsOriginals': true,
      }),
    );
    final controller = AppController(FakeBackend(autoSimulate: false))
      ..loadPrefs(dir.path);
    expect(controller.uiPrefs.autoUpdateCheck, isTrue);
    expect(controller.uiPrefs.dismissedUpdate, isNull);
    expect(controller.uiPrefs.enterSends, isFalse);
    expect(controller.uiPrefs.theme, ThemeChoice.dark);

    // Saving writes the new fields next to the old ones; a closed banner
    // is absent until there is one.
    controller.setUiPrefs(controller.uiPrefs.copyWith(autoUpdateCheck: false));
    var json = jsonDecode(prefs().readAsStringSync()) as Map;
    expect(json['autoUpdateCheck'], isFalse);
    expect(json.containsKey('dismissedUpdate'), isFalse);
    expect(json['slowLimit'], 25 << 20);
    expect(json['photosAsOriginals'], isTrue);

    controller.setUiPrefs(
      controller.uiPrefs.copyWith(dismissedUpdate: '1.2.0'),
    );
    json = jsonDecode(prefs().readAsStringSync()) as Map;
    expect(json['dismissedUpdate'], '1.2.0');
    final again = AppController(FakeBackend(autoSimulate: false))
      ..loadPrefs(dir.path);
    expect(again.uiPrefs.autoUpdateCheck, isFalse);
    expect(again.uiPrefs.dismissedUpdate, '1.2.0');
  });

  test('a file written by 1.0.0 (only the slow-connection size) loads: the '
      'size as it was, everything new at its default', () {
    prefs().writeAsStringSync(jsonEncode({'slowLimit': 25 << 20}));
    final controller = AppController(FakeBackend(autoSimulate: false));
    controller.loadPrefs(dir.path);
    expect(
      controller.connectionPrefs.askAbove,
      const SlowFiles.askAbove(25 << 20),
    );
    expect(controller.uiPrefs, const UiPrefs());

    // Saving a choice keeps the old field and its meaning.
    controller.setUiPrefs(
      const UiPrefs(theme: ThemeChoice.dark, language: LanguageChoice.zh),
    );
    final json = jsonDecode(prefs().readAsStringSync()) as Map;
    expect(json['slowLimit'], 25 << 20);
    expect(json['theme'], 'dark');
    expect(json['language'], 'zh');

    final again = AppController(FakeBackend(autoSimulate: false))
      ..loadPrefs(dir.path);
    expect(again.uiPrefs.theme, ThemeChoice.dark);
    expect(again.uiPrefs.language, LanguageChoice.zh);
    expect(again.uiPrefs.enterSends, isTrue);
    expect(again.connectionPrefs.askAbove, const SlowFiles.askAbove(25 << 20));
  });

  test('every language is kept by the name an older version wrote', () {
    // Stored by name: existing names never change, and a new language
    // (`ja`, `zhHant`) is read back as itself.
    expect(LanguageChoice.values.map((c) => c.name), [
      'system',
      'zh',
      'en',
      'ja',
      'zhHant',
    ]);
    for (final language in LanguageChoice.values) {
      final json = jsonDecode(jsonEncode(UiPrefs(language: language).toJson()));
      expect(UiPrefs.fromJson(json as Map<String, Object?>).language, language);
    }
  });

  test('every preference survives the file', () {
    const chosen = UiPrefs(
      enterSends: false,
      notifyMessages: false,
      notificationContent: false,
      theme: ThemeChoice.light,
      language: LanguageChoice.en,
      photosAsOriginals: true,
      autoUpdateCheck: false,
      dismissedUpdate: '1.4.2',
      urgentUpdate: UrgentUpdate(
        appVersion: '1.4.1',
        version: '1.5.0',
        urgency: UpdateUrgency.required,
      ),
    );
    AppController(FakeBackend(autoSimulate: false))
      ..loadPrefs(dir.path)
      ..setUiPrefs(chosen);
    final read = AppController(FakeBackend(autoSimulate: false))
      ..loadPrefs(dir.path);
    expect(read.uiPrefs, chosen);
  });

  test('a malformed file, or fields of the wrong kind, load as defaults', () {
    for (final content in [
      'not json',
      '[1, 2]',
      '',
      jsonEncode({
        'enterSends': 'no',
        'notifyMessages': 0,
        'theme': 'purple',
        'language': 7,
        'photosAsOriginals': 'yes',
        'autoUpdateCheck': 'no',
        'dismissedUpdate': 7,
        'urgentUpdate': 'required',
        'slowLimit': 'lots',
      }),
      // A remembered update that is not whole, or not urgent, is none.
      for (final urgent in [
        {'appVersion': '1.1.0', 'version': '1.2.0'},
        {'appVersion': '1.1.0', 'version': '1.2.0', 'urgency': 'normal'},
        {'appVersion': '1.1.0', 'version': '', 'urgency': 'required'},
        {'appVersion': 1, 'version': '1.2.0', 'urgency': 'important'},
        {'version': '1.2.0', 'urgency': 'important'},
      ])
        jsonEncode({'urgentUpdate': urgent}),
    ]) {
      prefs().writeAsStringSync(content);
      final controller = AppController(FakeBackend(autoSimulate: false))
        ..loadPrefs(dir.path);
      expect(controller.uiPrefs, const UiPrefs(), reason: content);
      expect(controller.connectionPrefs.askAbove, isNull, reason: content);
    }
  });

  test('a remembered important update is written as a small object and '
      'can be cleared', () {
    const urgent = UrgentUpdate(
      appVersion: '1.1.0',
      version: '1.2.0',
      urgency: UpdateUrgency.important,
    );
    final controller = AppController(FakeBackend(autoSimulate: false))
      ..loadPrefs(dir.path)
      ..setUiPrefs(const UiPrefs(urgentUpdate: urgent));
    var json = jsonDecode(prefs().readAsStringSync()) as Map;
    expect(json['urgentUpdate'], {
      'appVersion': '1.1.0',
      'version': '1.2.0',
      'urgency': 'important',
    });
    controller.setUiPrefs(
      controller.uiPrefs.copyWith(
        dismissedUpdate: '1.0.5',
        clearUrgentUpdate: true,
      ),
    );
    json = jsonDecode(prefs().readAsStringSync()) as Map;
    expect(json.containsKey('urgentUpdate'), isFalse);
    expect(json['dismissedUpdate'], '1.0.5');
  });

  test('no data directory: the values in memory stay', () {
    final controller = AppController(FakeBackend(autoSimulate: false))
      ..setUiPrefs(const UiPrefs(enterSends: false))
      ..loadPrefs('');
    expect(controller.uiPrefs.enterSends, isFalse);
  });

  test('the version shown without the release workflow is the one in '
      'pubspec.yaml', () {
    final pubspec = File('pubspec.yaml').readAsStringSync();
    final match = RegExp(
      r'^version:\s*([0-9]+\.[0-9]+\.[0-9]+)',
      multiLine: true,
    ).firstMatch(pubspec);
    expect(match, isNotNull);
    expect(appVersionFallback, match!.group(1));
    // `flutter test` passes no FERRYBEAM_VERSION.
    expect(appVersion, appVersionFallback);
  });
}
