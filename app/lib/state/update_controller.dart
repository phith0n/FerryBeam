import 'dart:async';
import 'dart:ffi' show Abi;
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../platform/app_log.dart';
import '../platform/platform_services.dart';
import '../platform/update_service.dart';
import '../version.dart';
import 'ui_prefs.dart';

/// Where "check for updates" and an update in progress stand.
enum UpdatePhase {
  /// Nothing running.
  idle,

  /// A check asked for under About is running (automatic checks are
  /// silent and do not show).
  checking,

  /// The new installer is being downloaded ([UpdateController.progress]).
  downloading,

  /// Windows: the installer runs; it closes FerryBeam and opens the new
  /// version. (On Android the system's installer asks the user instead, and
  /// the update stays offered meanwhile: no such phase.)
  installing,

  /// The download or the installer did not work; it can be tried again.
  failed,
}

/// What the last check asked for under About found.
enum UpdateCheckResult {
  /// No check asked for yet, or it found a new version (shown as such).
  none,

  /// This is the newest version.
  upToDate,

  /// The check did not work (no network, the server out of reach).
  failed,
}

/// Looks for a newer FerryBeam and, where the app can, installs it
/// (docs/development/app.md). Owned by `AppController`, which starts it once
/// the node runs and forwards its changes to the widgets.
///
/// * Automatic checks: [firstCheckDelay] after [start], then every
///   [checkInterval] while the app runs, and when the app comes to the front
///   [resumeCheckAfter] or more after the last one ([onResumed]), so an app
///   that is never closed hears of an update sooner. With "Check for updates
///   automatically" (`UiPrefs.autoUpdateCheck`) off they run all the same,
///   but an ordinary update they find is not shown ([offered]); an
///   important or required one is. A failed check says nothing and changes
///   nothing.
/// * [checkNow]: the row under About; its outcome is [lastCheck].
/// * [urgency]: the manifest says the update is important (shown whatever
///   "Later" says, without "Later") or required (also [sendingBlocked]).
///   The last successful check's urgency is kept in
///   `UiPrefs.urgentUpdate`, so the next run starts in the same state even
///   when its own check fails; a successful check replaces it, and another
///   app version ignores and clears it.
/// * [startUpdate]: Windows with the installer downloads the new installer
///   and runs it ([UpdateMode.install]); Android from the APK downloads the
///   new APK and hands it to the system's installer
///   ([UpdateMode.systemInstall]); a Mac copy that can replace itself hands
///   over to Sparkle ([UpdateMode.sparkle]); on iOS the App Store page opens
///   ([UpdateMode.store]); elsewhere (Linux among them, with the package
///   this copy was installed from) the package opens in the browser
///   ([UpdateMode.download]).
/// * [dismiss]: the banner (and the badge) of an ordinary update go until a
///   later version.
///
/// Nothing runs and nothing shows where [PlatformServices.updateMode] is
/// [UpdateMode.none] (Google Play).
class UpdateController extends ChangeNotifier {
  UpdateController({
    required this.service,
    required this.platform,
    this.currentVersion = appVersion,
    String? downloadRoot,
    this.firstCheckDelay = const Duration(seconds: 15),
    this.checkInterval = const Duration(hours: 24),
    this.resumeCheckAfter = const Duration(hours: 4),
    this.installTimeout = const Duration(minutes: 2),
    this.sparkleFeedUrl,
    DateTime Function()? clock,
    Abi? abi,
  }) : _clock = clock ?? DateTime.now,
       abi = abi ?? Abi.current(),
       downloadRoot =
           downloadRoot ??
           '${Directory.systemTemp.path}${Platform.pathSeparator}'
               'FerryBeam-update';

  final UpdateService service;
  final PlatformServices platform;

  /// This build's version, `X.Y.Z`.
  final String currentVersion;

  /// The folder the installer is downloaded into: on Android the one the
  /// native side names (`<cache>/update`, the only place it hands APKs to
  /// the system's installer from), elsewhere one in the temporary folder.
  /// It holds nothing else and is removed at [start], so an installer from
  /// an earlier update does not stay behind.
  final String downloadRoot;

  final Duration firstCheckDelay;
  final Duration checkInterval;

  /// How old the last check must be for [onResumed] to check again.
  final Duration resumeCheckAfter;

  final DateTime Function() _clock;

  /// How long the installer gets to close FerryBeam before the update counts
  /// as failed.
  final Duration installTimeout;

  /// [UpdateMode.sparkle]: the feed Sparkle reads instead of the one in
  /// `Info.plist`. Only test builds given `--update-url` have one
  /// ([UpdateSource.sparkleFeedUrl]); null everywhere else.
  final String? sparkleFeedUrl;

  /// The system and processor this copy was built for ([Abi.current]): on
  /// Linux it picks the arm64 or the x86-64 packages ([linuxUpdatePlatform]).
  final Abi abi;

  /// How this copy is updated; [UpdateMode.none] until [start] has asked.
  UpdateMode mode = UpdateMode.none;

  /// The newer version, once a check found one. The screen shows
  /// [offered].
  AppUpdate? available;

  /// The update to show: [available], unless it is an ordinary update that
  /// only an automatic check found while "Check for updates
  /// automatically" is off.
  AppUpdate? get offered {
    final update = available;
    if (!supported || update == null) return null;
    if (!update.urgency.urgent && !_foundByHand && !_prefs.autoUpdateCheck) {
      return null;
    }
    return update;
  }

  /// How strongly this copy is asked to update: that of [available] once a
  /// check of this run has worked, before that what the last run's check
  /// found for this app version (`UiPrefs.urgentUpdate`). Before [start]
  /// has asked how this copy is updated, the remembered state already
  /// counts, so sending is refused from the first frame; where there are no
  /// updates (Google Play) it is always normal.
  UpdateUrgency get urgency {
    if (_platformName == null || (_modeKnown && mode == UpdateMode.none)) {
      return UpdateUrgency.normal;
    }
    if (_checked) return available?.urgency ?? UpdateUrgency.normal;
    return _remembered?.urgency ?? UpdateUrgency.normal;
  }

  /// The version the banner names: [offered]'s, or before a check of this
  /// run has worked the remembered one's.
  String? get offeredVersion =>
      offered?.version ?? (_checked ? null : _remembered?.version);

  /// The update is required: nothing may be sent until it is installed
  /// (`AppController.sendText` and `sendFiles` refuse).
  bool get sendingBlocked => urgency == UpdateUrgency.required;

  /// [UiPrefs.urgentUpdate] when it is about this app version.
  UrgentUpdate? get _remembered {
    final kept = _prefs.urgentUpdate;
    return kept != null && kept.appVersion == currentVersion ? kept : null;
  }

  /// A check of this run has worked: [available] is what counts.
  bool _checked = false;

  /// [available] was found (or found again) by a check the user asked
  /// for, so it shows whatever the automatic-check switch says.
  bool _foundByHand = false;

  /// A check the user asked for waits for the check now running.
  bool _askedByHand = false;

  /// [start] has asked the platform how this copy is updated.
  bool _modeKnown = false;

  UpdatePhase phase = UpdatePhase.idle;

  /// 0..1 while [UpdatePhase.downloading].
  double? progress;

  UpdateCheckResult lastCheck = UpdateCheckResult.none;

  /// Updates exist for this copy of FerryBeam: the About row, the banner and
  /// the switch in Advanced settings show.
  bool get supported => mode != UpdateMode.none && _platformName != null;

  /// The banner on the main screen (and the badge on Settings): an
  /// important or required update (also one only remembered from the last
  /// run), or an ordinary one the user has not closed the banner of.
  bool get bannerVisible {
    if (!supported) return false;
    if (urgency.urgent) return true;
    final update = offered;
    return update != null &&
        laterVersion(update.version, _prefs.dismissedUpdate);
  }

  /// The name the update check uses for this platform (`ios` asks the App
  /// Store; Linux by package, [linuxUpdatePlatform]); null where there are
  /// no updates.
  String? get _platformName => platform.isIOS
      ? 'ios'
      : platform.isAndroid
      ? 'android'
      : platform.isMacOS
      ? 'macos'
      : platform.linuxPackage != null
      ? linuxUpdatePlatform(platform.linuxPackage, abi)
      : platform.isDesktop
      ? 'windows'
      : null;

  ValueListenable<UiPrefs>? _prefsSource;
  void Function(UiPrefs)? _savePrefs;
  UiPrefs get _prefs => _prefsSource?.value ?? const UiPrefs();
  bool? _autoCheck;

  /// Connects the preferences: `autoUpdateCheck`, `dismissedUpdate` and
  /// `urgentUpdate` are read from [prefs] and written with [save].
  /// `AppController` calls this once.
  void bindPrefs(ValueListenable<UiPrefs> prefs, void Function(UiPrefs) save) {
    _prefsSource?.removeListener(_onPrefs);
    _prefsSource = prefs;
    _savePrefs = save;
    _autoCheck = prefs.value.autoUpdateCheck;
    prefs.addListener(_onPrefs);
  }

  /// The switch was turned on or off (or the preferences were read again):
  /// an ordinary update found automatically shows or hides.
  void _onPrefs() {
    final auto = _prefs.autoUpdateCheck;
    if (auto == _autoCheck) return;
    _autoCheck = auto;
    if (!_disposed) notifyListeners();
  }

  bool _started = false;
  bool _disposed = false;
  Timer? _firstCheck;
  Timer? _periodicCheck;
  Timer? _installWatch;
  Future<bool>? _running;

  /// When the last check of this run began, whatever came of it (a failed
  /// one counts too, so without a network not every switch to the app asks
  /// again). Not stored: every start checks anyway.
  DateTime? _lastCheckAt;

  /// [UpdateMode.systemInstall]: the APK downloaded and verified in this
  /// run, and where it is. Another "Update" hands the same file over again
  /// as long as it is still there.
  (AppUpdate, String)? _verified;

  /// [UpdateMode.systemInstall]: the system's installer is being started.
  bool _handingOver = false;

  /// [UpdateMode.sparkle]: Sparkle's cycle runs.
  bool _sparkleRunning = false;

  /// Asks the platform how this copy is updated, clears what an earlier
  /// update left behind, and schedules the automatic checks. Only the first
  /// call does anything.
  Future<void> start() async {
    if (_started || _disposed) return;
    _started = true;
    if (_platformName == null) return;
    try {
      mode = await platform.updateMode();
    } catch (e) {
      AppLog.warn('update mode unknown: ${e.runtimeType}');
      mode = UpdateMode.none;
    }
    _modeKnown = true;
    if (_disposed) return;
    if (mode == UpdateMode.none) {
      notifyListeners();
      return;
    }
    _forgetOtherVersion();
    _removeLeftovers();
    notifyListeners();
    _schedule();
  }

  /// A remembered urgent update of another app version (the user has
  /// updated since): it goes.
  void _forgetOtherVersion() {
    final kept = _prefs.urgentUpdate;
    final save = _savePrefs;
    if (kept == null || save == null || kept.appVersion == currentVersion) {
      return;
    }
    save(_prefs.copyWith(clearUrgentUpdate: true));
  }

  /// Keeps what a successful check found: an important or required update
  /// is remembered for this app version, anything else clears what was.
  void _remember(AppUpdate? found) {
    final save = _savePrefs;
    if (save == null) return;
    final next = found == null || !found.urgency.urgent
        ? null
        : UrgentUpdate(
            appVersion: currentVersion,
            version: found.version,
            urgency: found.urgency,
          );
    if (next == _prefs.urgentUpdate) return;
    save(
      next == null
          ? _prefs.copyWith(clearUrgentUpdate: true)
          : _prefs.copyWith(urgentUpdate: next),
    );
  }

  /// The automatic checks run whatever the switch says; [offered] decides
  /// what shows.
  void _schedule() {
    _firstCheck?.cancel();
    _periodicCheck?.cancel();
    _firstCheck = null;
    _periodicCheck = null;
    if (!_started || _disposed || !supported) return;
    _firstCheck = Timer(firstCheckDelay, () {
      unawaited(_check(manual: false));
      _periodicCheck = Timer.periodic(
        checkInterval,
        (_) => unawaited(_check(manual: false)),
      );
    });
  }

  /// Synchronous: one small folder, once per run.
  void _removeLeftovers() {
    final dir = Directory(downloadRoot);
    try {
      if (dir.existsSync()) dir.deleteSync(recursive: true);
    } on FileSystemException {
      // An installer that still runs; it goes next time.
    }
  }

  /// The app came to the front (a desktop window got the focus, a phone
  /// app was opened again): checks if the last check is [resumeCheckAfter]
  /// old. Before the first check of this run there is nothing to do, it
  /// comes by itself.
  void onResumed() {
    final last = _lastCheckAt;
    if (last == null || _disposed) return;
    final age = _clock().difference(last);
    // Negative: the computer's clock was set back, the age is unknown.
    if (!age.isNegative && age < resumeCheckAfter) return;
    unawaited(_check(manual: false));
  }

  /// "Check for updates" under About.
  Future<void> checkNow() => _check(manual: true);

  Future<void> _check({required bool manual}) async {
    if (!supported ||
        phase == UpdatePhase.downloading ||
        phase == UpdatePhase.installing) {
      return;
    }
    if (manual) {
      _askedByHand = true;
      phase = UpdatePhase.checking;
      lastCheck = UpdateCheckResult.none;
      notifyListeners();
    }
    // An automatic check that is already running answers this one too.
    final running = _running ??= _fetch().whenComplete(() => _running = null);
    final ok = await running;
    if (_disposed || !manual) return;
    if (phase == UpdatePhase.checking) phase = UpdatePhase.idle;
    lastCheck = !ok
        ? UpdateCheckResult.failed
        : available == null
        ? UpdateCheckResult.upToDate
        : UpdateCheckResult.none;
    notifyListeners();
  }

  Future<bool> _fetch() async {
    final name = _platformName;
    if (name == null) return false;
    _lastCheckAt = _clock();
    try {
      final found = await service.check(name, currentVersion);
      if (_disposed) return true;
      // Shown whatever the switch says when the user asked for this check,
      // or when it is what such a check found before.
      _foundByHand =
          _askedByHand || (_foundByHand && found != null && found == available);
      _askedByHand = false;
      _checked = true;
      available = found;
      _remember(found);
      notifyListeners();
      return true;
    } catch (_) {
      // The bridge has logged why; what was found (or remembered) stays.
      _askedByHand = false;
      return false;
    }
  }

  /// "Update" / "Download" on the banner, under About or on the notice
  /// that replaces the send box. With only a remembered important or
  /// required update (no check of this run has worked), a fresh check
  /// comes first and the update goes on from what it found; nothing is
  /// ever installed from what was stored. If that check fails, [lastCheck]
  /// says so.
  Future<void> startUpdate() async {
    if (!supported) return;
    if (available == null) {
      if (!urgency.urgent || phase == UpdatePhase.checking) return;
      await checkNow();
      if (_disposed) return;
    }
    final update = available;
    if (update == null) return;
    switch (mode) {
      case UpdateMode.none:
        return;
      case UpdateMode.store:
        // The App Store page; the store installs the update.
        try {
          await platform.openUrl(update.url);
        } catch (e) {
          AppLog.warn('App Store page not opened: ${e.runtimeType}');
        }
      case UpdateMode.download:
        // A copy from the Windows portable zip gets the zip again; a Linux
        // copy gets its own kind of package (its own manifest entry).
        final url = _platformName == 'windows'
            ? update.portableUrl ?? update.url
            : update.url;
        try {
          await platform.openUrl(url);
        } catch (e) {
          AppLog.warn('download page not opened: ${e.runtimeType}');
        }
      case UpdateMode.install:
        await _install(update);
      case UpdateMode.systemInstall:
        await _installWithSystem(update);
      case UpdateMode.sparkle:
        await _updateWithSparkle(update);
    }
  }

  /// macOS: hands over to Sparkle, which shows its own windows, installs
  /// the update in place and opens FerryBeam again; nothing shows here. When
  /// Sparkle finds no newer version or fails, the package opens in the
  /// browser as in [UpdateMode.download]: the signed manifest said there is
  /// one. When the user postponed or cancelled it, the update stays offered.
  /// "Update" again while Sparkle runs only brings its window forward.
  Future<void> _updateWithSparkle(AppUpdate update) async {
    if (_sparkleRunning) {
      // The native side joins the running cycle; its outcome is handled by
      // the first call.
      unawaited(
        platform
            .updateApp(feedUrl: sparkleFeedUrl)
            .then<void>((_) {}, onError: (Object _) {}),
      );
      return;
    }
    _sparkleRunning = true;
    AppUpdaterOutcome outcome;
    try {
      AppLog.info('handing update ${update.version} to Sparkle');
      outcome = await platform.updateApp(feedUrl: sparkleFeedUrl);
    } catch (e) {
      AppLog.warn('Sparkle not started: ${e.runtimeType}');
      outcome = AppUpdaterOutcome.failed;
    } finally {
      _sparkleRunning = false;
    }
    switch (outcome) {
      case AppUpdaterOutcome.finished || AppUpdaterOutcome.cancelled:
        return;
      case AppUpdaterOutcome.notFound || AppUpdaterOutcome.failed:
        if (_disposed) return;
        AppLog.warn(
          'Sparkle did not update (${outcome.name}); opening the package',
        );
        try {
          await platform.openUrl(update.url);
        } catch (e) {
          AppLog.warn('download page not opened: ${e.runtimeType}');
        }
    }
  }

  /// Where the installer of [update] is downloaded to.
  String installerPath(AppUpdate update) {
    final version = update.version.replaceAll(RegExp(r'[^0-9A-Za-z.+-]'), '_');
    final name = mode == UpdateMode.systemInstall
        ? 'FerryBeam-$version.apk'
        : 'FerryBeam-$version-Setup.exe';
    return '$downloadRoot${Platform.pathSeparator}$name';
  }

  /// Downloads [update] to [dest] with its size and SHA-256 checked,
  /// showing the progress. False when it failed; the phase then says so.
  Future<bool> _download(AppUpdate update, String dest) async {
    phase = UpdatePhase.downloading;
    progress = 0;
    lastCheck = UpdateCheckResult.none;
    notifyListeners();
    var percent = 0;
    try {
      Directory(downloadRoot).createSync(recursive: true);
      await service.download(update, dest, (received) {
        if (_disposed || phase != UpdatePhase.downloading) return;
        final fraction = update.size <= 0
            ? 0.0
            : (received / update.size).clamp(0.0, 1.0);
        final now = (fraction * 100).floor();
        progress = fraction;
        if (now != percent) {
          percent = now;
          notifyListeners();
        }
      });
      return true;
    } catch (e) {
      // A failed download is logged by the bridge.
      if (e is! UpdateFailure) {
        AppLog.warn('update not downloaded: ${e.runtimeType}');
      }
      if (_disposed) return false;
      phase = UpdatePhase.failed;
      progress = null;
      notifyListeners();
      return false;
    }
  }

  /// Android from the APK: downloads the APK (once per run) and hands it to
  /// the system's installer. The system then asks the user, who may say no,
  /// and an update closes FerryBeam without opening it again; so nothing
  /// waits for it here: the update stays offered as before. When the
  /// installer cannot be started, the APK opens in the browser instead.
  Future<void> _installWithSystem(AppUpdate update) async {
    if (phase == UpdatePhase.downloading || _handingOver) return;
    final dest = installerPath(update);
    if (!_stillVerified(update, dest)) {
      _verified = null;
      if (!await _download(update, dest) || _disposed) return;
      _verified = (update, dest);
      phase = UpdatePhase.idle;
      progress = null;
      notifyListeners();
    }
    _handingOver = true;
    try {
      AppLog.info('handing update ${update.version} to the system installer');
      await platform.installUpdate(dest);
    } catch (e) {
      AppLog.warn('system installer not started: ${e.runtimeType}');
      try {
        await platform.openUrl(update.url);
      } catch (e) {
        AppLog.warn('download page not opened: ${e.runtimeType}');
      }
    } finally {
      _handingOver = false;
    }
  }

  /// [dest] is the APK of [update] this run downloaded and verified, and it
  /// is still there whole.
  bool _stillVerified(AppUpdate update, String dest) {
    if (_verified != (update, dest)) return false;
    try {
      final file = File(dest);
      return file.existsSync() && file.lengthSync() == update.size;
    } on FileSystemException {
      return false;
    }
  }

  /// Windows with the installer: downloads the installer, runs it, and
  /// counts the update as failed if FerryBeam is still running after
  /// [installTimeout].
  Future<void> _install(AppUpdate update) async {
    // Never two downloads at once, nor one while the installer runs.
    if (phase == UpdatePhase.downloading || phase == UpdatePhase.installing) {
      return;
    }
    final dest = installerPath(update);
    if (!await _download(update, dest) || _disposed) return;
    try {
      phase = UpdatePhase.installing;
      progress = null;
      notifyListeners();
      AppLog.info('installing update ${update.version}');
      await platform.installUpdate(dest);
      // The installer closes this process within seconds. Still here after
      // [installTimeout]: it did not run.
      _installWatch?.cancel();
      _installWatch = Timer(installTimeout, () {
        if (_disposed || phase != UpdatePhase.installing) return;
        AppLog.warn('update installer did not close the app');
        phase = UpdatePhase.failed;
        notifyListeners();
      });
    } catch (e) {
      AppLog.warn('update not installed: ${e.runtimeType}');
      if (_disposed) return;
      phase = UpdatePhase.failed;
      progress = null;
      notifyListeners();
    }
  }

  /// Closes the banner for the version shown; it comes back for a later
  /// one. About keeps showing it. Not for an important or required update
  /// (the banner has no "Later" then).
  void dismiss() {
    final version = available?.version;
    final save = _savePrefs;
    if (version == null || save == null || urgency.urgent) return;
    save(_prefs.copyWith(dismissedUpdate: version));
  }

  @override
  void dispose() {
    _disposed = true;
    _firstCheck?.cancel();
    _periodicCheck?.cancel();
    _installWatch?.cancel();
    _prefsSource?.removeListener(_onPrefs);
    super.dispose();
  }
}

/// The update manifest's entry for a Linux copy installed as [package]
/// ([PlatformServices.linuxPackage]) and built for [abi]: `linux` (the
/// `.deb`), `linux-rpm`, or `linux-tar` for the archive, which is also what a
/// copy without a known package gets. A copy built for arm64
/// ([Abi.linuxArm64]) reads `linux-arm64`, `linux-arm64-rpm` and
/// `linux-arm64-tar` instead; any other is the x86-64 one.
@visibleForTesting
String linuxUpdatePlatform(String? package, Abi abi) {
  final base = abi == Abi.linuxArm64 ? 'linux-arm64' : 'linux';
  return switch (package) {
    'deb' => base,
    'rpm' => '$base-rpm',
    _ => '$base-tar',
  };
}

/// [version] is later than [than] (null: nothing to compare with). Numeric
/// `X.Y.Z` parts are compared as numbers; versions that are not plain
/// numbers only count as later when they differ.
@visibleForTesting
bool laterVersion(String version, String? than) {
  if (than == null) return true;
  List<int>? parts(String v) {
    final out = <int>[];
    for (final p in v.split('.')) {
      final n = int.tryParse(p);
      if (n == null) return null;
      out.add(n);
    }
    return out;
  }

  final a = parts(version);
  final b = parts(than);
  if (a == null || b == null) return version != than;
  for (var i = 0; i < a.length || i < b.length; i++) {
    final x = i < a.length ? a[i] : 0;
    final y = i < b.length ? b[i] : 0;
    if (x != y) return x > y;
  }
  return false;
}
