import 'dart:async';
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
///   [checkInterval] while the app runs, as long as "Check for updates
///   automatically" (`UiPrefs.autoUpdateCheck`) is on. A failed check says
///   nothing and changes nothing.
/// * [checkNow]: the row under About; its outcome is [lastCheck].
/// * [startUpdate]: Windows with the installer downloads the new installer
///   and runs it ([UpdateMode.install]); Android from the APK downloads the
///   new APK and hands it to the system's installer
///   ([UpdateMode.systemInstall]); a Mac copy that can replace itself hands
///   over to Sparkle ([UpdateMode.sparkle]); on iOS the App Store page opens
///   ([UpdateMode.store]); elsewhere (Linux among them, with the package
///   this copy was installed from) the package opens in the browser
///   ([UpdateMode.download]).
/// * [dismiss]: the banner (and the badge) go until a later version.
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
    this.installTimeout = const Duration(minutes: 2),
    this.sparkleFeedUrl,
  }) : downloadRoot =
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

  /// How long the installer gets to close FerryBeam before the update counts
  /// as failed.
  final Duration installTimeout;

  /// [UpdateMode.sparkle]: the feed Sparkle reads instead of the one in
  /// `Info.plist`. Only test builds given `--update-url` have one
  /// ([UpdateSource.sparkleFeedUrl]); null everywhere else.
  final String? sparkleFeedUrl;

  /// How this copy is updated; [UpdateMode.none] until [start] has asked.
  UpdateMode mode = UpdateMode.none;

  /// The newer version, once a check found one.
  AppUpdate? available;

  UpdatePhase phase = UpdatePhase.idle;

  /// 0..1 while [UpdatePhase.downloading].
  double? progress;

  UpdateCheckResult lastCheck = UpdateCheckResult.none;

  /// Updates exist for this copy of FerryBeam: the About row, the banner and
  /// the switch in Advanced settings show.
  bool get supported => mode != UpdateMode.none && _platformName != null;

  /// The banner on the main screen (and the badge on Settings): a newer
  /// version the user has not closed the banner of.
  bool get bannerVisible {
    final update = available;
    return supported &&
        update != null &&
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
      ? linuxUpdatePlatform(platform.linuxPackage)
      : platform.isDesktop
      ? 'windows'
      : null;

  ValueListenable<UiPrefs>? _prefsSource;
  void Function(UiPrefs)? _savePrefs;
  UiPrefs get _prefs => _prefsSource?.value ?? const UiPrefs();
  bool? _autoCheck;

  /// Connects the preferences: `autoUpdateCheck` and `dismissedUpdate` are
  /// read from [prefs] and written with [save]. `AppController` calls this
  /// once.
  void bindPrefs(ValueListenable<UiPrefs> prefs, void Function(UiPrefs) save) {
    _prefsSource?.removeListener(_onPrefs);
    _prefsSource = prefs;
    _savePrefs = save;
    _autoCheck = prefs.value.autoUpdateCheck;
    prefs.addListener(_onPrefs);
  }

  /// The switch was turned on or off (or the preferences were read again).
  void _onPrefs() {
    final auto = _prefs.autoUpdateCheck;
    if (auto == _autoCheck) return;
    _autoCheck = auto;
    _schedule();
  }

  bool _started = false;
  bool _disposed = false;
  Timer? _firstCheck;
  Timer? _periodicCheck;
  Timer? _installWatch;
  Future<bool>? _running;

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
    if (_disposed || mode == UpdateMode.none) return;
    _removeLeftovers();
    notifyListeners();
    _schedule();
  }

  void _schedule() {
    _firstCheck?.cancel();
    _periodicCheck?.cancel();
    _firstCheck = null;
    _periodicCheck = null;
    if (!_started || _disposed || !supported || !_prefs.autoUpdateCheck) {
      return;
    }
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

  /// "Check for updates" under About.
  Future<void> checkNow() => _check(manual: true);

  Future<void> _check({required bool manual}) async {
    if (!supported ||
        phase == UpdatePhase.downloading ||
        phase == UpdatePhase.installing) {
      return;
    }
    if (manual) {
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
    try {
      final found = await service.check(name, currentVersion);
      if (_disposed) return true;
      if (found != available) {
        available = found;
        notifyListeners();
      }
      return true;
    } catch (_) {
      // The bridge has logged why.
      return false;
    }
  }

  /// "Update" / "Download" on the banner or under About.
  Future<void> startUpdate() async {
    final update = available;
    if (update == null || !supported) return;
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
  /// one. About keeps showing it.
  void dismiss() {
    final version = available?.version;
    final save = _savePrefs;
    if (version == null || save == null) return;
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
/// ([PlatformServices.linuxPackage]): `linux` (the `.deb`), `linux-rpm`, or
/// `linux-tar` for the archive, which is also what a copy without a known
/// package gets.
@visibleForTesting
String linuxUpdatePlatform(String? package) => switch (package) {
  'deb' => 'linux',
  'rpm' => 'linux-rpm',
  _ => 'linux-tar',
};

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
