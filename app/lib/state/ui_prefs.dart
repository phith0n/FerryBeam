import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../platform/update_service.dart' show UpdateUrgency;

/// "Theme" on the settings page.
enum ThemeChoice { system, light, dark }

/// "Language" on the settings page. Stored by name in `ui-prefs.json`, so a
/// value is never renamed and a new language goes at the end. `zh` is
/// Simplified Chinese, `zhHant` Traditional Chinese.
enum LanguageChoice { system, zh, en, ja, zhHant }

/// How the app behaves on this device, chosen on the settings page or where
/// the choice is used. Only
/// the app reads these; the core never sees them. Kept in
/// `<data dir>/ui-prefs.json` next to [ConnectionPrefs] (see
/// [readPrefsJson]); a field that is missing or unreadable is its default.
@immutable
class UiPrefs {
  const UiPrefs({
    this.enterSends = true,
    this.notifyMessages = true,
    this.notificationContent = true,
    this.theme = ThemeChoice.system,
    this.language = LanguageChoice.system,
    this.photosAsOriginals = false,
    this.autoUpdateCheck = true,
    this.dismissedUpdate,
    this.urgentUpdate,
  });

  /// Computers: Enter sends and Shift+Enter starts a new line; off, Enter
  /// starts a new line and Ctrl+Enter (Command+Enter on a Mac) sends.
  final bool enterSends;

  /// Computers: system notifications for new messages and finished
  /// downloads. Pairing requests are notified either way.
  final bool notifyMessages;

  /// Computers and Android: a notification shows the text or the file name;
  /// off, only the sending device and a count.
  final bool notificationContent;

  final ThemeChoice theme;
  final LanguageChoice language;

  /// Phones: "Send photos as originals" in the "+" menu. Off, picked photos
  /// are converted before sending (`PlatformServices.preparePhotos`).
  final bool photosAsOriginals;

  /// Where there are updates (not Google Play): tell the user about a newer
  /// FerryBeam found by the automatic checks (Advanced settings). Off, the
  /// checks still run but only an important or required update is shown;
  /// "Check for updates" under About shows any.
  final bool autoUpdateCheck;

  /// The version whose banner the user closed; the banner comes back only
  /// for a later one. Null: none closed.
  final String? dismissedUpdate;

  /// The last successful update check found an important or required
  /// update ([UrgentUpdate]); kept so that the app is in that state from
  /// the start of the next run, before (or without) a check of its own.
  /// Null: none, or the last check found none.
  final UrgentUpdate? urgentUpdate;

  /// [clearUrgentUpdate]: [urgentUpdate] becomes null.
  UiPrefs copyWith({
    bool? enterSends,
    bool? notifyMessages,
    bool? notificationContent,
    ThemeChoice? theme,
    LanguageChoice? language,
    bool? photosAsOriginals,
    bool? autoUpdateCheck,
    String? dismissedUpdate,
    UrgentUpdate? urgentUpdate,
    bool clearUrgentUpdate = false,
  }) => UiPrefs(
    enterSends: enterSends ?? this.enterSends,
    notifyMessages: notifyMessages ?? this.notifyMessages,
    notificationContent: notificationContent ?? this.notificationContent,
    theme: theme ?? this.theme,
    language: language ?? this.language,
    photosAsOriginals: photosAsOriginals ?? this.photosAsOriginals,
    autoUpdateCheck: autoUpdateCheck ?? this.autoUpdateCheck,
    dismissedUpdate: dismissedUpdate ?? this.dismissedUpdate,
    urgentUpdate: clearUrgentUpdate ? null : urgentUpdate ?? this.urgentUpdate,
  );

  Map<String, Object?> toJson() => {
    'enterSends': enterSends,
    'notifyMessages': notifyMessages,
    'notificationContent': notificationContent,
    'theme': theme.name,
    'language': language.name,
    'photosAsOriginals': photosAsOriginals,
    'autoUpdateCheck': autoUpdateCheck,
    'dismissedUpdate': ?dismissedUpdate,
    'urgentUpdate': ?urgentUpdate?.toJson(),
  };

  static UiPrefs fromJson(Map<String, Object?> json) {
    bool flag(String key, {bool fallback = true}) => switch (json[key]) {
      final bool value => value,
      _ => fallback,
    };
    T choice<T extends Enum>(String key, List<T> values, T fallback) {
      final raw = json[key];
      for (final v in values) {
        if (v.name == raw) return v;
      }
      return fallback;
    }

    return UiPrefs(
      enterSends: flag('enterSends'),
      notifyMessages: flag('notifyMessages'),
      notificationContent: flag('notificationContent'),
      theme: choice('theme', ThemeChoice.values, ThemeChoice.system),
      language: choice(
        'language',
        LanguageChoice.values,
        LanguageChoice.system,
      ),
      photosAsOriginals: flag('photosAsOriginals', fallback: false),
      autoUpdateCheck: flag('autoUpdateCheck'),
      dismissedUpdate: switch (json['dismissedUpdate']) {
        final String version when version.isNotEmpty => version,
        _ => null,
      },
      urgentUpdate: UrgentUpdate.fromJson(json['urgentUpdate']),
    );
  }

  @override
  bool operator ==(Object other) =>
      other is UiPrefs &&
      other.enterSends == enterSends &&
      other.notifyMessages == notifyMessages &&
      other.notificationContent == notificationContent &&
      other.theme == theme &&
      other.language == language &&
      other.photosAsOriginals == photosAsOriginals &&
      other.autoUpdateCheck == autoUpdateCheck &&
      other.dismissedUpdate == dismissedUpdate &&
      other.urgentUpdate == urgentUpdate;

  @override
  int get hashCode => Object.hash(
    enterSends,
    notifyMessages,
    notificationContent,
    theme,
    language,
    photosAsOriginals,
    autoUpdateCheck,
    dismissedUpdate,
    urgentUpdate,
  );

  @override
  String toString() => 'UiPrefs(${toJson()})';
}

/// An important or required update, as the last successful check of
/// [appVersion] found it ([UiPrefs.urgentUpdate]). Only what the screen
/// needs before a check of its own: never a package address or hash, so
/// "Update" always starts from a fresh, verified check.
@immutable
class UrgentUpdate {
  const UrgentUpdate({
    required this.appVersion,
    required this.version,
    required this.urgency,
  });

  /// The version of FerryBeam that was asked to update. Another version
  /// (the user updated) ignores this.
  final String appVersion;

  /// The version offered, for the banner's words.
  final String version;

  /// [UpdateUrgency.important] or [UpdateUrgency.required].
  final UpdateUrgency urgency;

  Map<String, Object?> toJson() => {
    'appVersion': appVersion,
    'version': version,
    'urgency': urgency.name,
  };

  /// Null unless [json] is an object with both versions and an urgency of
  /// `important` or `required`.
  static UrgentUpdate? fromJson(Object? json) {
    if (json is! Map<String, Object?>) return null;
    final (appVersion, version, urgency) = (
      json['appVersion'],
      json['version'],
      json['urgency'],
    );
    if (appVersion is! String || appVersion.isEmpty) return null;
    if (version is! String || version.isEmpty) return null;
    final level = switch (urgency) {
      'important' => UpdateUrgency.important,
      'required' => UpdateUrgency.required,
      _ => null,
    };
    if (level == null) return null;
    return UrgentUpdate(
      appVersion: appVersion,
      version: version,
      urgency: level,
    );
  }

  @override
  bool operator ==(Object other) =>
      other is UrgentUpdate &&
      other.appVersion == appVersion &&
      other.version == version &&
      other.urgency == urgency;

  @override
  int get hashCode => Object.hash(appVersion, version, urgency);

  @override
  String toString() => 'UrgentUpdate(${toJson()})';
}

/// `<data dir>/ui-prefs.json`; null without a data directory (the demo
/// backend, tests).
File? prefsFileIn(String? dataDir) {
  if (dataDir == null || dataDir.isEmpty) return null;
  return File('$dataDir${Platform.pathSeparator}ui-prefs.json');
}

/// The JSON object in `ui-prefs.json`, or null when there is no file to
/// read. A missing, unreadable or malformed file is an empty object: every
/// preference at its default.
Map<String, Object?>? readPrefsJson(String? dataDir) {
  final file = prefsFileIn(dataDir);
  if (file == null) return null;
  try {
    final json = jsonDecode(file.readAsStringSync());
    return json is Map<String, Object?> ? json : const {};
  } catch (_) {
    return const {};
  }
}
