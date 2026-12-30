/// Compile-time switch for everything that exists only to drive the app from
/// scripts: debug launch options (`--data-dir`, `--join`, `--send-file`,
/// `--auto-accept`, `--shot` ...), the `FakeBackend` switch and
/// `TestHooks`.
///
/// Off unless the build says `--dart-define=FB_TEST_HOOKS=true`
/// (`tool/build_test_hooks.ps1`). Builds for users never set it, so every
/// branch guarded by it is a constant `false` and the AOT compiler drops the
/// code and its strings. The Android side has the matching
/// `BuildConfig.FB_TEST_HOOKS`, the Windows runner `#ifdef FB_TEST_HOOKS`,
/// both derived from the same dart-define.
const bool kTestHooks = bool.fromEnvironment('FB_TEST_HOOKS');

/// A private server and relay that stand in for the official service, set at
/// build time (`tool/build_test_hooks.ps1 -DevServer .. -DevRelay ..`).
const String kDevServer = String.fromEnvironment('FB_DEV_SERVER');
const String kDevRelay = String.fromEnvironment('FB_DEV_RELAY');

/// Both are given. Constant false without [kTestHooks].
const bool kDevStack = kTestHooks && kDevServer != '' && kDevRelay != '';
