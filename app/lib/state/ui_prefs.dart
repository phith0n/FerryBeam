import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

/// "Theme" on the settings page.
enum ThemeChoice { system, light, dark }

/// "Language" on the settings page.
enum LanguageChoice { system, zh, en }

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

  /// Windows, macOS and Android outside Google Play: look for a newer
  /// FerryBeam by itself (Advanced settings). Off, only "Check for updates"
  /// under About looks.
  final bool autoUpdateCheck;

  /// The version whose banner the user closed; the banner comes back only
  /// for a later one. Null: none closed.
  final String? dismissedUpdate;

  UiPrefs copyWith({
    bool? enterSends,
    bool? notifyMessages,
    bool? notificationContent,
    ThemeChoice? theme,
    LanguageChoice? language,
    bool? photosAsOriginals,
    bool? autoUpdateCheck,
    String? dismissedUpdate,
  }) => UiPrefs(
    enterSends: enterSends ?? this.enterSends,
    notifyMessages: notifyMessages ?? this.notifyMessages,
    notificationContent: notificationContent ?? this.notificationContent,
    theme: theme ?? this.theme,
    language: language ?? this.language,
    photosAsOriginals: photosAsOriginals ?? this.photosAsOriginals,
    autoUpdateCheck: autoUpdateCheck ?? this.autoUpdateCheck,
    dismissedUpdate: dismissedUpdate ?? this.dismissedUpdate,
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
      other.dismissedUpdate == dismissedUpdate;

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
  );

  @override
  String toString() => 'UiPrefs(${toJson()})';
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
