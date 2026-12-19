# Testing

This document is for contributors: how FerryBeam is tested, what each automated suite covers, how to run
the roster simulator, the CLI smoke test, the Flutter tests and the end-to-end scripts that drive real
builds on PCs and phones, and the checklist of manual checks on real devices. Setting up the
toolchain is covered in [getting-started.md](getting-started.md).

## Strategy

Tests are layered from cheap to expensive, and each change is checked at the cheapest layer that can show
the problem:

| Layer | What runs | Typical cost |
|---|---|---|
| Unit tests | Pure functions and the store (`cargo test --lib`, `flutter test`) | seconds |
| In-process integration | Several real `Node`s in one process, talking through an in-process relay, an in-process server or an in-memory Bluetooth radio | a few minutes for all crates |
| Roster simulator | Random user-action sequences against real roster code on an in-memory network | seconds by default; scalable |
| CLI smoke test | Several `ferrybeam` processes on one machine over real sockets | a few minutes |
| End-to-end scripts | Real app builds on a PC and phones, driven by test hooks | 10–25 minutes per script |
| Manual checks | Real devices in a person's hands, only for what a change touched | minutes |

Guidelines:

- Test what a change touched, plus the automated suites that run unattended. There is no full regression
  round, by people or by agents, neither per change nor per release.
- Each change gets the narrowest test that would have caught it; do not add end-to-end runs by default. An
  end-to-end script is for a change to connectivity, pairing or transfer that nothing narrower covers.
- A person checks on a real device only behaviour that the change touched and no automated test can see
  (for example a system permission prompt), and only those steps.
- A flaky failure that does not reproduce is not a release blocker; investigate it if it comes back.
- **No automated test touches the official relay or server.** The CLI tests, the smoke test and the
  end-to-end scripts set `FERRYBEAM_NO_OFFICIAL_SERVICES=1` (or use the `offline` relay policy); app builds
  with test hooks start the core with official services off, so they use iroh's public relays and no server.

## Rust tests

```sh
cargo test -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo test -p ferrybeam-core --test transfer          # one integration suite
cargo test -p ferrybeam-core --lib roster             # unit tests matching a name
```

Unit tests sit next to the code in `src/` (the store's receiving rules are tested in
`crates/ferrybeam-core/src/store_tests.rs`). Integration suites live in each crate's `tests/` directory; the
core's shared helpers (`tests/common/mod.rs`) start several nodes in one process with an in-process relay
server. None of them needs network access beyond loopback.

### `ferrybeam-core/tests`

| Suite | Covers |
|---|---|
| `pairing_sync.rs` | Pairing and text sync both ways; declined, expired, reused and malformed tickets; three devices converging; a removed member being refused; the `Offline` policy without any server; local-network (mDNS) rediscovery. |
| `roster.rs` | One test per roster guarantee ([membership.md](../architecture/membership.md)) over real connections: pairing always succeeds, three devices converge, strangers stay out, a removed device is out once it connects, an older removal does not undo a newer pairing, membership changes delete no messages. |
| `roster_sim.rs` | The merge-order property test and the user-action simulator (below). |
| `messages.rs` | Point-to-point messages ([messaging.md](../architecture/messaging.md)): only named recipients receive, "all devices" means the members at that moment, waiting for and expiring undeliverable messages, delete here vs. everywhere, removed and leaving devices. |
| `transfer.rs` | File transfer ([file-transfer.md](../architecture/file-transfer.md)): integrity and safe names, folders, cancel and delete, resume after either side restarts, fetching from another recipient, changed or missing sources, size and free-space limits, hash checking, quarantine (macOS) and mark-of-the-web (Windows) on received files. |
| `policy_security.rs` | Relay policies and slow-link file rules, a path change mid-transfer, refusal of strangers and removed devices on every protocol, mailbox and direct sync giving the same result, settings persistence. |
| `paths.rs` | Pairing and reconnecting when a direct address is one-way or a black hole, or the relay is dead; tickets naming the relay right after start; devices finding each other after both changed relays. |
| `reconnect.rs` | A peer that dies without a goodbye and comes straight back is not shut out by the stale connection. |
| `lifecycle.rs` | Pairing answers racing shutdown, unreachable vs. interrupted pairings, quick shutdown, what a restart writes, cleared data meaning a new identity, releasing files on shutdown. |
| `storage.rs` | Files kept inside the data directory: moving the data directory, export and cleanup, files handed over for sending, orphan sweeping, storage warnings. |
| `server_mailbox.rs` | The built-in server client against an in-process `ferrybeam-server`: mailbox delivery without duplicates, push payloads, the allow list following membership, an unreachable or full server, rate limits, wake requests. |
| `ble.rs` | Bluetooth as the only transport, using an in-memory radio (range, ~100 KB/s, link cuts, adapter state). |
| `review_ble.rs`, `review_msgs.rs` | Security-review reproductions kept as regression tests. In `review_msgs.rs`, `holds_*` and `fixed_*` tests assert a protection; `defect_*` and `limit_*` tests assert that a known, accepted limitation still behaves as documented and must be turned around if it is fixed. |
| `shared.rs` | The process-wide shared node driven from plain threads, as JNI code calls it. |

The core also writes a fixture that pins the encrypted envelope format for the iOS notification extension:
`tests/data/envelope-v4.json`, regenerated with
`cargo test -p ferrybeam-core --lib write_envelope_fixture -- --ignored`. A unit test fails when the envelope
format changes without regenerating it. On macOS, `sh app/ios/NotificationService/check/check_opener.sh`
checks the extension's Swift decryption and notification wording against the same file.

### `ferrybeam-server/tests`

| Suite | Covers |
|---|---|
| `api.rs` | Every endpoint, success and each error path. |
| `auth.rs` | Request signatures, timestamp window, nonce replay. |
| `limits.rs` | Envelope and mailbox size, expiry and cleanup, rate limits, client address behind a reverse proxy. |
| `relay_auth.rs` | The `iroh-relay` admission callback. |
| `fcm.rs`, `apns.rs` | The FCM HTTP v1 and APNs senders against mock Google / Apple servers (token exchange, request format, error handling). |
| `lifecycle.rs` | Graceful shutdown and persistence across restarts. |
| `log_redaction.rs` | No envelope content, full push token or relay token in logs (kept in its own test binary on purpose). |

### `ferrybeam-cli/tests/cli.rs`

Runs the built `ferrybeam` binary: argument parsing, JSON output shapes and exit codes, the local channel
of `ferrybeam run` (including rejecting a wrong token), the message for a mismatched database layout, and
messages between two paired instances. Instances use the `offline` policy.

`ferrybeam-api` has unit tests only (signing, types, client errors).

## Roster simulator

`crates/ferrybeam-core/tests/roster_sim.rs` tests the device roster in two ways:

1. `merge_order_property`: random sets of valid records merged in random orders and batch splits must give
   the same members and verdicts.
2. A user-action simulator: 3–5 devices, each a real `Roster` with its own key and a skewed wall clock, on an
   in-memory transport (internet on/off, Bluetooth-only links between some devices, a delayed mailbox). It
   plays random pairings (sometimes cut off), removals, leaves, wipes and reconnections, then lets everything
   settle, checking the roster guarantees along the way. Real-world cases run first as fixed scenarios;
   every membership problem found on real devices should become a new fixed scenario.

It runs as part of `cargo test`. Environment variables:

| Variable | Effect |
|---|---|
| `FERRYBEAM_SIM_RUNS` | Number of random sequences (default 300; the property test runs a quarter as many). |
| `FERRYBEAM_SIM_SEED` | Run only this seed and print its trace. A failure prints the seed and the command to rerun it. |
| `FERRYBEAM_SIM_KEEP_GOING` | Do not stop at the first failing sequence; print every failing seed and count failures by kind. |
| `FERRYBEAM_SIM_TRACE` | Print the trace of every fixed scenario. |

For a long run, use a release build:

```sh
FERRYBEAM_SIM_RUNS=20000 cargo test --release -p ferrybeam-core --test roster_sim
```

## CLI smoke test

`crates/ferrybeam-cli/smoke/smoke.py` (Python standard library only) starts several CLI instances on one
machine, each with its own data directory and its own `ferrybeam run` process, and drives them with one-shot
commands over the local channel. Instances `A` and `B` run throughout; `C`, `E` and `F` join for specific
scenarios.

| # | Scenario |
|---|---|
| 1 | Pairing: A creates a ticket, B uses it; member lists match. Required by every other scenario. |
| 2 | Text both ways; timelines identical. |
| 3 | A file over 100 MB (default 150 MB): hash comparison, time and throughput. |
| 4 | Resume: the receiver is killed mid-transfer, restarted, and the transfer resumes. |
| 5 | Directory: a nested directory is kept in the data directory; `export` rebuilds the structure; `storage` and `cleanup --dry-run`. |
| 6 | Policies: by default no official relay or server is used; with `--slow-files never` on the receiver a 30 MiB file arrives only over the direct path; with the `offline` relay policy on both sides they reconnect over direct addresses. |
| 7 | Removal: C joins, A removes C; C can no longer send, A's later "all devices" text skips C. |
| 8 | One-shot mode: A without `run` sends text and a file (exits after B has it), `ticket --yes` and `pair`. |
| 9 | Leave: E joins and leaves; A and B stop listing E; E ends up alone. |
| 10 | To one device: A sends text and a file to B only; F has neither, and `download` returns `not_found`. |
| 11 | From a recipient: A sends a file to B and F; B downloads, A stops, F gets it from B. |
| 12 | Offline recipient: B is offline, A's text is `waiting`; B returns, it becomes `delivered`. |
| 13 | Delete: `delete` affects only this device; `delete --everywhere` removes the message on every device involved, including one that was offline at the time. |

```sh
cargo build --release -p ferrybeam-cli
python crates/ferrybeam-cli/smoke/smoke.py [--bin PATH] [--big-mb 150] [--only 1,3,4] [--keep] [--work DIR]
```

- `--only` picks scenarios (1 is always added). A failing scenario 1 stops the run; after any other failure
  the script restarts the daemons that should be running and continues. The exit code is 0 only if every
  selected scenario passed.
- The work directory is a new temporary directory, deleted at the end unless `--keep`.
- **Waits.** The CLI has no timeouts of its own for `pair`, `accept`, `remove` and `leave`; the core decides
  how long they wait (see [cli.md](../reference/cli.md)). A scenario that seems stuck is usually waiting on one
  of these.
- **Stale data directories.** The core refuses a data directory whose database layout differs from the
  current one (`storage` error naming the directory). After a layout change, delete old directories passed
  with `--work`, or rebuild the binary if it is older than the code.

## App tests

In `app/`:

```sh
flutter analyze
flutter test                     # widget tests and unit tests over the fake backend
```

`flutter test` runs everything under `app/test/` against `FakeBackend`, with no native library: widget
tests of the main screens and flows (`app_test.dart`, pairing and relay choices, error snack bars, start
failures, the outbox, image safety, Bluetooth bridge and iOS push plumbing) and unit tests of the
bridge-to-app model mapping (`rust_mapping_test.dart`). Tests that look widgets up by their English text use
the strings from the `.arb` files, so update them when copy changes.

Tests that need extra setup are skipped unless enabled:

| Test | Enable with | What it does |
|---|---|---|
| `rust_backend_e2e_test.dart` | `FB_BRIDGE_LIB` = path of a release build of the bridge library (`cd rust && cargo build --release`; `ferrybeam_bridge.dll`, `libferrybeam_bridge.dylib` or `.so` under `rust/target/release/`) | Two real nodes in one process: pairing, pending pairing requests, text both ways, files both ways (one over 100 MB). |
| `screenshots_test.dart` | `FB_SHOTS=1` | Renders the settings screen sections to PNG with the real fonts, over the fake backend. |
| `screenshots_ui_test.dart` | `FB_SHOTS=1`, optional `FB_SHOTS_DIR` (default `build/shots`) | Renders the main screens as iOS / macOS would show them, in both languages and themes. Its `store` group (`--plain-name store`) renders the screens behind the App Store pictures, at an iPhone's full resolution ([app-store-listing.md](app-store-listing.md)). |

Other native tests:

- **Bridge crate:** `cd app/rust && cargo test --lib` (key protectors, known folders).
- **Windows runner C++:** `powershell -File app\tool\test_windows_native.ps1` compiles
  `windows/runner/file_safety.cpp` and its test with the Visual Studio C++ tools (no Flutter) and checks the
  dangerous-file-type rules, default-app lookup and the "from the Internet" mark. Prints `RESULT: PASS/FAIL`.
- **iOS notification extension:** `check_opener.sh`, described under the core tests above.

## Web tests

In `web/` (the core's WebAssembly package must be built for the last command: `npm run build:core`):

```sh
npm run typecheck
npm test                 # vitest: the store, formatting and wording, the worker protocol, the policy
npm run build:e2e        # the bundle as built for users, but never talking to FerryBeam's services
```

`npm test` runs in Node with no browser: the store against the fake backend, how failures cross between page and
worker, and that the Content-Security-Policy lists exactly the relay and server the core's constants name. The
browser module's code that runs outside a browser (the key protector's format, the worker's JSON) is tested with
`cargo test -p ferrybeam-web`. The file system layer of the core in a real browser is checked by hand: build the
core with `npm run build:core:dev`, run `npm run dev:core` and call `await ferrybeam.selfTest()` in the page's
console.

### Manual browser proof with a CLI node

Whether a browser device really pairs and transfers is seen only in a browser. Like every test, it stays away from
FerryBeam's services: the e2e build uses iroh's public relays and no server.

```sh
cd web && npm run build:e2e && npm run preview:e2e       # http://localhost:4173
export FERRYBEAM_NO_OFFICIAL_SERVICES=1                  # in a second terminal
ferrybeam --data-dir ./cli init --name cli
ferrybeam --data-dir ./cli run                           # keep it running
ferrybeam --data-dir ./cli pair "<code from the page>"   # in a third terminal
ferrybeam --data-dir ./cli text hello
ferrybeam --data-dir ./cli send ./some-file
```

Then check in the page: the CLI device appears as connected, the text and the file arrive, a file over 10 MiB asks
before downloading, the page's own text and files reach the CLI (`ferrybeam --data-dir ./cli timeline`, `devices`
shows the page as `web` on the `relay`), and a second tab says the device is open elsewhere. Only the steps a change
touched need repeating. Delete `./cli` and the site's data (the browser's site settings) afterwards.

## Test-hook builds

The end-to-end scripts drive real app builds through debug launch options (`--data-dir`, `--join`,
`--ticket-out`, `--auto-accept`, `--send-file`, `--send-generated`, `--test-log`, `--policy`, ...; the full
list is in [app.md](app.md)). These exist only in builds made with `--dart-define=FB_TEST_HOOKS=true`; in
normal builds they are compiled out and launch options are ignored.

A test-hook build is always a separate app so it can sit next to the real FerryBeam on the same device
without touching its data, keys or single-instance lock:

| Platform | Test-hook app | How |
|---|---|---|
| Android | `app.ferrybeam.dev` ("FerryBeam Dev", amber icon) | Gradle switches the application ID when it sees `FB_TEST_HOOKS=true`, and refuses any other combination. Launch options arrive in the `fb_args` intent extra; the activity class keeps its `app.ferrybeam` package, so start it as `app.ferrybeam.dev/app.ferrybeam.MainActivity`. |
| macOS, iOS | `app.ferrybeam.dev` (amber icon) | The `dev` flavour (scheme `dev`, configuration `Release-dev`). Dart refuses to start a hooks build that is not this flavour. On iOS, relative paths in launch options resolve against the app's data container. |
| Windows | "FerryBeam Dev" (same `ferrybeam.exe` name) | The runner's `FB_TEST_HOOKS` macro gives it its own single-instance mutex, window title, tray tooltip and start-with-Windows entry, and Dart its own data directory `%LOCALAPPDATA%\FerryBeam-dev`, so it runs next to an installed FerryBeam. Several hooks instances can run side by side only with `--data-dir`. |

Hooks builds never use the official relay or server. **Never give a hooks build to users.**

| Script | Host | Produces (under `app/build/hooks/`) |
|---|---|---|
| `app/tool/build_test_hooks.ps1 [-SkipWindows] [-SkipAndroid] [-WindowsRelease]` | Windows | `windows/ferrybeam.exe` (debug, hooks), `windows-release/ferrybeam.exe` (release, hooks; for speed tests), `app-release-hooks.apk` (`app.ferrybeam.dev`), `app-release-default.apk` (`app.ferrybeam`, no hooks). Checks each APK's package name with `aapt2`. |
| `app/tool/build_test_hooks.sh [--hooks-only\|--default-only]` | macOS / Linux | The two APKs, as above. Sources `scripts/env-macos.sh` on macOS and first checks that cargokit's Dart build tool can run. |
| `app/tool/build_test_hooks_macos.sh [--skip-hooks] [--skip-default]` | macOS | `macos/FerryBeam.app` (dev flavour, hooks) and `macos-default/FerryBeam.app` (no hooks); verifies signatures and that the default build contains no hook strings. |
| `app/tool/build_test_hooks_ios.sh [--skip-hooks] [--skip-default]` | macOS | `ios/Runner.app` (dev flavour, hooks) and `ios-default/Runner.app`; checks bundle IDs, hook strings and signatures and prints entitlements. Devices must be in the team's development provisioning profile. |

The Windows hooks build is a debug build, so its Rust core is unoptimised and slow at moving bytes; use
`-WindowsRelease` for speed measurements. The Apple and Android hooks builds are release builds.

**Checking that hooks are gone.** The strings `FB_TEST`, `auto-accept`, `send-generated`, `ticket-out`,
`test-log`, `TestHooks` and `FakeBackend` appear only in hook code. They must be absent from a normal build's
Dart AOT snapshot (`libapp.so` in the APK, `data/app.so` on Windows, `App.framework/App` on Apple). The build
scripts and the `security` stages of the phone scripts check this automatically.

## End-to-end scripts

All scripts live in `app/tool/`, need the test-hook builds above, run unattended, and end with a
`RESULT: PASS/FAIL` line or a `summary.txt` of per-stage results. Each compares SHA-256 hashes of every file
it sends.

Rules for phones, built into the scripts:

- Only the test app `app.ferrybeam.dev` is installed, cleared, started or stopped. The real `app.ferrybeam`
  is never touched on Android (its APK is only inspected statically). System settings are never changed.
- The phone must be unlocked, awake, and (for LAN tests) on the same Wi-Fi as the computer. A locked iPhone
  stops `e2e_ios.py`; nothing is retried.
- Scripts default to a particular test device; pass your own with `-Serial` / `--serial` (adb serial) or
  `--udid` (iPhone).
- Received files live inside the app's private storage, so the phone side is checked from the hooks' log
  lines (`FB_TEST download progress …`, `FB_TEST download done … sha256=…`); the computer side hashes the
  files itself.

### Windows

| Script | What it does |
|---|---|
| `e2e_windows.ps1` | Two instances on one PC (separate `--data-dir`s): A writes a ticket and auto-accepts, B joins; text both ways, files both ways (3 MB, 120 MB, 2 MB). Phase 2: both stop, A restarts and sends a 1 GB file, B comes up, is killed past 30 % and restarted, and must resume. Options: `-SkipResume`, `-BigMb`, `-ResumeMb`, `-Policy offline` (both sides LAN-only before pairing; the ticket then carries direct addresses only), `-Exe`, `-Keep`. Screenshots in `<work>\shots`. |
| `e2e_windows_files.ps1` | Received-file handling: B saves every file via "Save as", opens a program (warning shown, never run), a file no app handles (dialog, cancel) and a zip (opens), deletes FerryBeam's copy after saving a large file; checks the `Zone.Identifier` mark on received files and saved copies, then starts B over as a new device and checks received files are gone while saved copies remain. |
| `e2e_cli_gui.ps1` | CLI ↔ Windows app: the CLI runs as a daemon and issues a ticket, the app joins, the CLI accepts via `requests` / `accept`; text and files (25 MB / 30 MB) both ways. `-Policy offline` available. Needs `target\release\ferrybeam.exe`. |
| `test_windows_native.ps1` | C++ unit tests of the runner (see App tests). |
| `shots.ps1` | Screenshots of the app's own rendering, one launch per shot (hooks build). |

### Windows + Android phone

| Script | What it does |
|---|---|
| `android_followup.ps1` | The full phone round (about 25 minutes; `-Phases` selects stages). `security`: static checks of the normal APK (package name, no hook strings, Kotlin built without hooks) and refusal of `file://` and own-provider shares on the dev app. `pair`: fresh data, phone joins the PC's ticket, text both ways. `speed`: each build in `-SpeedExes`, both directions, `-SpeedRuns` times (median) of `-SpeedMiB`. `flap`: path observation with debug logs (idle 330 s, then three 40 MiB sends). `p2w`: phone generates a 110 MiB file, PC verifies. `resume` (`resume_w2p`, `resume_p2w`): 300 MiB with the receiver killed mid-way. `offline`: fresh LAN-only pairing and transfers. `cli`: the CLI daemon pairs with the phone. Results in `%TEMP%\fb-android-followup\summary.txt`; filtered, masked logs are copied to `app/build/evidence/android-followup/`. Clears the dev app's data at the end. |
| `ble_e2e.ps1` | Bluetooth only: with relays off, the Windows hooks build and the phone pair, exchange text and a file each way (`-MiB`, `-Direction both\|w2p\|p2w`, `-SkipInstall`); reports the path the PC saw (should be Bluetooth) and the speed. The phone must have no network (Wi-Fi off, no SIM); the first output line says whether it has a Wi-Fi address. |
| `ble_pair.ps1` | Bluetooth pairing and one text only. |

### macOS / iOS hosts

| Script | What it does |
|---|---|
| `e2e_mac_android.py` | Computer ↔ Android phone over adb. Computer side: `--peer mac` (macOS hooks build, default) or `--peer cli` (`--cli` path). Stages: `pair_m2p`, `files`, `resume_m2p`, `resume_p2m` (receiver killed at `--kill-at`, default 25 %; checks whether the partial file was kept), `pair_p2m` (the phone issues the ticket), `security`. Defaults (2 MiB files, 4 MiB resume, 600 s per step) assume the two devices are on different networks and may only reach each other through a public relay; use `--file-mb` / `--resume-mb` for larger files on a LAN. `--ticket-relay patch\|off` and `--ticket-drop-direct` are diagnostics for tickets. Results in `<work>/summary.txt` and `summary.json`; masked logs in `<work>/evidence/`. |
| `e2e_ios.py` | Two real devices, at least one an iPhone: `--combo mac-ios` (default), `ios-android`, `mac-android`, the reverse orders, and `mac-mac` (checks the script's logic on one Mac). Stages: `pair_ab`, `files`, `resume_ab`, `resume_ba`, `pair_ba`, `security` (normal build has no hook strings and ignores launch options; on Android only static checks). The iPhone is driven with `xcrun devicectl` with a timeout on every call; three consecutive timeouts abort the run. Keep FerryBeam Dev in the foreground and the phone unlocked while it runs; only one person may drive a phone at a time. |

Each transfer records the path it took (`via=direct|relay` from the hooks, `done_path` from the CLI), the
speed, and each side's connection-state changes.

## Manual checklist for real devices

A menu of manual checks, not a routine: pick only the items a change touched and that no automated test
covers. Use release builds (not hooks builds); wipe app data first when the item is about a first launch.

**Pairing and membership** (three devices, for example Mac, iPhone and an Android phone; about 15 minutes)

1. First launch shows no choices or prompts beyond the system's own permission dialogs.
2. Pair A and B by scanning the QR code, then C by pasting the code; all three list each other.
3. Pair two devices with Bluetooth only (phone in airplane mode with Bluetooth on).
4. Remove C from A; C learns it is out; pair C again.
5. Remove each other on two devices at once; pair them again.
6. Clear data on one device ("start over"); pair it again.

**Content**

7. Text both ways; a message to one device reaches only that device.
8. A small file and a file over 100 MB both ways on the same Wi-Fi (fast path).
9. A file between devices on different networks: small files go through, a file above the slow-link
   threshold asks first.
10. Kill the receiving app mid-transfer and reopen it; the download resumes.
11. Share a photo and a file into FerryBeam from another app (share sheet / share menu, drag and drop on
    desktop, paste).
12. Open, save and delete a received file; check storage settings show and free the space.

**Background and notifications**

13. With FerryBeam in the background, a text from another device produces a notification; tapping it opens
    the conversation.
14. iPhone: with FerryBeam swiped away, a text from another device still produces a notification (push via
    the official server).
15. Desktop: closing the window keeps FerryBeam in the tray / menu bar; launch at login starts it minimised.

**Build hygiene**

16. The release builds carry no hook strings and ignore launch options (the `security` stage of the phone
    scripts, or the string check above for desktop builds).
