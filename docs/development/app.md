# The Flutter app

This document is for developers working on the FerryBeam app in `app/`: how the project is laid out, how state
flows from the Rust core to the screen, the backend interface and its two implementations, where each platform
keeps data and keys, logging and diagnostics, the platform integrations, localization and copy rules, the
launch parameters that exist only in test builds, regenerating the Rust bindings, and why each dependency was
chosen. Per-platform build quirks and pitfalls are in [platform-notes.md](platform-notes.md); test scripts are in
[testing.md](testing.md); release signing and store submission are in [releasing.md](releasing.md).

The app is a thin shell around the core library `ferrybeam-core`. The UI calls only the core's `Node` facade
(through the bridge); it never touches the network or the database. Everything the user sees can be re-read
from the core at any time.

## Project layout

```
app/
  pubspec.yaml                 dependencies (see "Dependencies")
  l10n.yaml                    gen-l10n settings (class L10n, output lib/l10n/gen)
  flutter_rust_bridge.yaml     binding generator settings (crate::api in rust/ -> lib/src/rust)
  analysis_options.yaml        excludes generated code and rust_builder
  assets/fonts/                Atkinson Hyperlegible Next / Mono with their OFL licence texts
  lib/
    main.dart                  entry: picks the backend, data directory and key, runs the app, starts BLE
    app.dart                   FerryBeamApp: MaterialApp, theme, locale, AppScope, lifecycle handling
    launch_options.dart        launch parameters (only --minimized outside test builds)
    backend/                   the seam between UI and core
      backend.dart             FerryBeamBackend interface
      models.dart              data types and events
      rust_backend.dart        RustBackend: the real core through the bridge
      rust_mapping.dart        pure mapping bridge types -> models (unit tested)
      fake_backend.dart        FakeBackend: in-memory demo for UI work and widget tests
      connection_choice.dart   "Connection server" / slow-link choices <-> core settings
      relay_choice.dart        custom relay URL validation and connection test
      relay_limits.dart        shared-relay file size cap (build define FB_RELAY_MAX_FILE_MB, default 100)
    state/
      app_controller.dart      AppController: mirrors the backend, turns events into notices
      outbox.dart              cleanup of copies made for sending (phones; pasted pictures on computers)
    platform/                  everything that talks to the host OS
      platform_services.dart   PlatformServices interface (+ NoopPlatformServices for tests)
      real_platform_services.dart  implementation over method channels and plugins
      ble_bridge.dart          Bluetooth channel <-> core (docs/architecture/bluetooth.md)
      ios_push.dart            APNs token and notification-extension keys (iOS)
      notification_permission.dart  asks for notification permission once another device is paired
      app_log.dart             Dart side of the persistent log
      clipboard_image.dart     image encoding for the clipboard; pasted pictures as PNG files
      relay_probe.dart         "Test connection" for a custom relay
    ui/
      shell.dart               AppShell: navigation, notices, shares, notification taps
      scope.dart               AppScope (InheritedNotifier)
      format.dart              sizes, times, localized error texts
      timeline/                conversation list, conversation page, entries, delivery state, send-to dialog
      devices/                 devices page, device detail, add device, scanner, removal
      files/                   file actions, dangerous-type list, image viewer, safe image decoding
      settings/                settings, advanced settings, storage, connection diagnostics
      widgets/                 route glyph, adaptive (iOS-style) widgets, action menu, QR view, page frame
    theme/                     colour, type and shape tokens; ThemeData
    l10n/                      app_en.arb, app_zh.arb, app_zh_Hant.arb, app_ja.arb, language.dart; gen/ is generated
    dev/                       compiled only into test builds (kTestHooks): flags.dart, test_hooks.dart, test_file.dart
    src/rust/                  generated Dart bindings (do not edit)
  rust/                        bridge crate ferrybeam_bridge (outside the root Cargo workspace)
    src/api/node.rs            what Dart sees: opaque FbNode, plain structs, event enums
    src/ble.rs                 the core's Bluetooth driver as a Dart stream
    src/ble_linux.rs           Linux only: the Bluetooth native layer on BlueZ, behind C entry points
    src/keys.rs                identity key protectors (DPAPI, KEK sealing), Windows known folders, Linux XDG folders
    src/runtime.rs             the bridge's own tokio runtime
    src/diag.rs                tracing -> persistent log, native log entry points
    src/android.rs, apple.rs   JNI / C entry points (JNI context, network changes, log lines)
  rust_builder/                cargokit plugin that builds the bridge crate from Gradle, CMake and CocoaPods
  android/ ios/ linux/ macos/ windows/  platform runners and native code (see "Platform integrations")
  test/                        widget, unit and in-process end-to-end tests
  tool/                        build and test scripts (see testing.md)
```

## State management

There is no state management library. Three layers:

1. **`FerryBeamBackend`** (`lib/backend/backend.dart`) is the only seam to the core. The UI depends on nothing
   else for data.
2. **`AppController extends ChangeNotifier`** (`lib/state/app_controller.dart`) mirrors the backend: this device
   (`self`), the circle, settings, pending pairing requests, the conversation list (`conversations`), the open
   conversation (`openScope`, `openItems`), the newest page of all messages (`items`, used by notifications, the
   foreground service and test hooks), unread counts per conversation (memory only), send preparation progress
   (`preparing`), uploads to other devices (`uploads`), whether the relay is out of reach (`relayDown`) and the
   pairing in progress. It subscribes to `backend.events()`:
   - `TimelineChanged(id?)`: with an ID, re-reads only that item and the conversation list; without, re-reads
     everything. New incoming items produce one `IncomingNotice` per conversation.
   - `TransferProgress`, `UploadProgress`, `SendPreparing`: update the item or progress in place.
   - `PeerStateChanged`, `CircleChanged`: update the members / re-read the circle.
   - `PairingRequested`, `Paired`, `TicketSpent`, `RelayConfirmNeeded`, `StorageWarning`, `BackendError`: notices
     or re-reads.
   It exposes a `notices` stream; `AppShell` decides whether a notice becomes a dialog, a snackbar or a system
   notification.
3. **`AppScope`** (`lib/ui/scope.dart`) is an `InheritedNotifier<AppController>` placed in `MaterialApp.builder`,
   above the Navigator, so dialogs and pushed pages see it too. `AppScope.of(context)` subscribes,
   `AppScope.read(context)` does not, `AppScope.platformOf(context)` returns the platform services.

All host features (tray, sharing, clipboard, notifications, files) go through `PlatformServices`. Widget tests use
`NoopPlatformServices` and `FakeBackend`, so they touch no method channel, plugin or network.

The app's own small preferences are JSON files in the data directory: `ui-prefs.json`, `ui-last-target.json`
(last choice in the send-to dialog), `ui-list-width.json` (conversation list width on wide screens),
`ui-storage.json` (storage reminder shown), `ui-ble.json` (Bluetooth permission asked). Everything else is core
state.

`ui-prefs.json` is one JSON object (`ConnectionPrefs` in `backend/connection_choice.dart` and `UiPrefs` in
`state/ui_prefs.dart`, written together by `AppController`):

| Field | Meaning | Default |
|---|---|---|
| `slowLimit` | the last "ask above" size (bytes, or `"unlimited"`), shown again after "always wait" | none |
| `enterSends` | computers: Enter sends (`false`: Ctrl+Enter / ⌘+Enter sends) | `true` |
| `notifyMessages` | computers: notifications for new messages and finished downloads | `true` |
| `notificationContent` | computers and Android: notifications show the text or file name | `true` |
| `theme` | `system`, `light` or `dark` | `system` |
| `language` | `system`, `zh` (Simplified Chinese), `zhHant` (Traditional Chinese), `en` or `ja` | `system` |
| `photosAsOriginals` | phones: "Send photos as originals" in the "+" menu | `false` |
| `autoUpdateCheck` | "Check for updates automatically" in Advanced settings ([Updates](#updates)) | `true` |
| `dismissedUpdate` | the version whose update banner the user closed with "Later"; absent until then | none |
| `urgentUpdate` | an important or required update the last successful check found: `{"appVersion", "version", "urgency"}` ([Updates](#updates)); absent otherwise | none |

A missing file, a malformed one or a field that is missing or of the wrong kind means that field's default, so a
file from an older version loads as it is. `main` reads the file before `runApp` (`AppController.loadPrefs`), so
the first frame already has the chosen theme and language.

## The backend interface

`FerryBeamBackend` mirrors the core's `Node` facade one to one; the methods are documented in
[core-api.md](../reference/core-api.md) and in the Dart file. The contract every implementation keeps:

- No call blocks on the network. Without internet, server or relay the calls still return and the node works on
  the LAN (and Bluetooth).
- `events()` is a broadcast stream without replay. All state can be re-read (`circle`, `timeline`,
  `conversations`, `settings`, `uploads`, `pendingPairingRequests`), so a listener that attaches late loses
  nothing.
- Failures the user can act on are thrown as `BackendException(code, message)`, with `code` the core's stable
  error code; failures of background work arrive as `BackendError` events.
- `start` is idempotent: a second start for the same data directory returns the same running node.

Things the app adds or decides on its side:

- Phones send files with `sendFilesMoving` (the core moves the app's own cached copy into its storage); desktops
  send with `sendFiles` (the core reads the user's file in place), except a picture pasted from the clipboard,
  which only exists as the app's own copy and goes with `sendFilesMoving`.
- `checkPresence()` is called whenever the app returns to the foreground, so stale online states are corrected
  within seconds.
- `relayConnected()` is polled every 5 seconds; after 30 seconds without the relay (unless the user chose LAN
  only), the conversation page shows a notice that only devices on the same Wi-Fi can be reached.
- `envelopeOpenKey()` is used only to hand the key to the iOS notification service extension.
- `handlePush()` exists in the interface; no platform calls it yet (iOS handles wake pushes natively, Android has
  no push).

### RustBackend

- The bridge exposes an opaque `FbNode`, which wraps the process-wide shared node (`Node::start_shared`). Data
  are plain structs; enum-like fields are the core's stable snake_case strings (`"direct"`,
  `"need_relay_confirm"`, `"invalid_ticket"` ...), mapped in `rust_mapping.dart` with `switch`, so the mapping is
  unit tested without the native library (`test/rust_mapping_test.dart`).
- Async core methods run on the bridge's own tokio runtime (`runtime.rs`), not on flutter_rust_bridge's executor:
  the node lives as long as the process, not a Dart isolate.
- **Subscribe, then read.** `start` opens the single event stream; the Rust side subscribes to `node.events()`
  and first sends `FbEvent::Subscribed`. `start` returns only after that, and only then does `AppController.init`
  read device, circle, settings, pending requests and timeline. `Lagged` and `removed_from_circle` map to a full
  re-read.
- Throughput (`bytesPerSecond`) is computed in Dart over a 2-second window of progress events.
- `shutdown` shuts the node down first and cancels the event subscription without awaiting it (awaiting would
  hang on the native port).
- Builds with test hooks start the core with `official_services = false`: the relay setting "official" then
  uses iroh's public relays and no server is contacted, while the settings page still shows "official".
- **Start failures.** If the node cannot open its data directory (`storage`: database layout from another build
  or damaged; `key_protector`), the start page explains it and offers "Clear this device's data and start again"
  (shut down, delete the data directory including received files, start as a new device). On macOS and iOS,
  `keychain_unavailable` has no clear button (clearing would not help), and `identity_key_mismatch` offers the
  reset with a stronger confirmation.

### FakeBackend

`FakeBackend` keeps everything in memory and can simulate other devices, transfers and pairing
(`pairError`, `pairDelay`, `simulatePaired`, `liveTickets`, `ticketsVoided` for tests). `otherDevices` seeds up
to four other devices: a phone, a laptop on a slow line, an offline home server and, only when asked for (4), a
web browser on the relay; the default is the first three. It is used by widget
tests and, in test builds, by `--backend=fake` for demos and screenshots. It must follow the same contract as
`RustBackend`; when the interface changes, update both.

## The bridge crate and bindings

`app/rust` (crate `ferrybeam_bridge`) has its own empty `[workspace]` and is not part of the root workspace:
cargokit builds it on its own, for the host and for each Android ABI, into `app/rust/target`. It depends on the
core by path and pins `iroh` to the same exact version and features as the core (one copy is built).

The Dart side loads the bridge library from inside the installed app only (`_bridgeLibrary()` in `main.dart`):
the DLL next to `ferrybeam.exe` on Windows, the framework inside the app bundle by absolute path on macOS and
iOS, and the packaged `.so` by name on Android. flutter_rust_bridge's default loader would first look in
`<current directory>/rust/target/release/` and in a directory named by an environment variable, which would let a
stale or planted library run inside FerryBeam. The in-process end-to-end test still uses the default loader (or
`FB_BRIDGE_LIB`).

**Regenerating bindings.** After changing anything under `app/rust/src/api`, run in `app/`:

```
flutter_rust_bridge_codegen generate
```

The codegen binary must be exactly the version pinned in `pubspec.yaml` and `app/rust/Cargo.toml` (2.13.0;
install with `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked`). It needs `freezed` and
`build_runner` in dev dependencies because the bridge has Rust enums that carry data. Generated files are
`lib/src/rust/**` and `rust/src/frb_generated.rs`; commit them. When the core adds an event variant, map it in
`api/node.rs`, regenerate, and add the branch in Dart (the analyzer reports missing cases).

Release builds of the bridge keep `panic = "unwind"`: iroh's Android DNS setup relies on catching a panic when no
JNI context is installed. Do not set `panic = "abort"` in the core or the bridge.

## Data directory and key storage

The data directory holds the database, the identity key, logs, the app's preference files and received and sent
files (under `files/`; see [file-transfer.md](../architecture/file-transfer.md)). The identity key file
(`identity.key`) is always protected by a platform mechanism:

| Platform | Data directory | Identity key protection |
|---|---|---|
| Windows | `%LOCALAPPDATA%\FerryBeam` (known-folder API, resolved in Rust) | DPAPI, current user, extra entropy `ferrybeam identity key v1` (`rust/src/keys.rs`) |
| Linux | `$XDG_DATA_HOME/app.ferrybeam`, by default `~/.local/share/app.ferrybeam` (resolved in Rust; named after the application ID, so it is never the command-line client's `~/.local/share/ferrybeam`) | File permissions only: the core's plain key file with mode 0600, in a data directory that `FbNode::start` creates with mode 0700 before anything else is written there (a directory that already exists keeps the mode it has). No keyring and no KEK: a keyring that is locked (automatic login) or missing (a minimal desktop) would stop the app from starting |
| Android | app-private `files/ferrybeam` | A 32-byte key-encryption key (KEK) in `files/kek.bin`, encrypted with AES-256-GCM under a key that never leaves the Android Keystore (alias `ferrybeam_kek_wrap`; `KeyVault.kt`). Kotlin unwraps the KEK and passes it to Rust, which seals the identity key with ChaCha20-Poly1305. If the Keystore is unavailable, the core's unprotected key file is used and a warning is logged. |
| macOS | `~/Library/Application Support/FerryBeam` | Same sealing; the KEK is a generic password in the user's login keychain (`macos/Runner/KeyVault.swift`), trusted only if it is in the login keychain, its access list trusts exactly FerryBeam's designated requirement and its partition is exactly FerryBeam's team. No KEK: the node does not start (`keychain_unavailable`). |
| iOS | `Library/Application Support/FerryBeam` inside the app container, excluded from backups, invisible in the Files app | Same sealing; the KEK is in the data protection keychain, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, not synchronized, in the access group `<team>.<bundle ID>` (`ios/Runner/KeyVault.swift`). No KEK: the node does not start. |
| Test builds | `--data-dir=PATH` | as on the platform |

The keychain service name is `<bundle ID>.identity-kek`, so the test flavour (`app.ferrybeam.dev`) never reads the
real item. A sealed key file is `FBK1` + `FBS1` + nonce + ciphertext (68 bytes). On Android, `allowBackup` is
false: a device identity must not be restored onto another device. On iOS the data directory is excluded from
backups for the same reason; a new phone starts as a new device. Why the macOS and iOS key code differ is
explained at the top of the two `KeyVault.swift` files.

Default device names: the computer name on Windows, macOS and Linux, the system device name (or the model) on Android,
and "iPhone" on iOS
(`UIDevice.current.name` returns only that without a special entitlement).

## Logs and connection diagnostics

Every build, including release builds, writes `<data dir>/logs/ferrybeam.log`. Above 2 MB it is renamed to
`ferrybeam.log.1` (replacing the previous one), so the two files stay under about 4 MB. The tracing layer is in
`rust/src/diag.rs` (default filter `info` plus the core's `QUIET_LOG_DIRECTIVES`); masking, writing, rotation and
reading the tail are in the core (`ferrybeam_core::logfile`). The same warning is written at most once an hour.
The command-line client logs to stderr only.

Format: `time(UTC) LEVEL target: message key=value…`. Lines whose target starts with `ferrybeam_core::` come from
the core; `app::dart`, `app::android`, `app::ios`, `app::macos` are the app's own (Dart through the bridge's
`write_log`, Kotlin through JNI `NativeBridge.writeLog`, Swift through the C entry point `ferrybeam_log`). All go
through the same masking. Lines written before the node opens its log (start-up, launch by a push) are buffered,
at most 200, and written with their original times.

Masking happens before anything is written: public IPv4 addresses become `a.b.x.x`, global IPv6 keeps the first
two groups; private, loopback and link-local addresses are kept. Hex strings of 16+ characters (device IDs, keys,
hashes) and alphanumeric strings of 10+ characters are cut to 8. Item IDs are written as
`<author 8 chars>:<last 6 digits of stamp>`. The log never contains message text, file names, pairing codes,
keys or push tokens; device names are written.

What can be read from a user's log (all `info` unless noted): app start and the reason iOS launched the app;
node start and start failures; foreground/background changes; push tokens received (not the token) and wake
pushes; network changes as reported by the OS and by the core; relay connected/lost; server registration, mailbox
reads, offline delivery and wake requests; `peer path` (direct/relay/ble, address class, RTT) and
`peer offline`; messages sent and received (counts and item IDs); downloads queued, `transfer ended` (direction,
result, size, duration, speed, paths used, resume offset, interruptions), downloads not started and why; Android
foreground service start/stop; Bluetooth adapter changes, start/stop, permission result, attach/detach, refused
commands; pairing steps; platform errors that would otherwise be swallowed (`warn`). Per-link Bluetooth traffic,
empty mailbox polls and scan window switches are `debug` only. In test builds, `--log=iroh=debug,ferrybeam_core=debug`
adds filter directives (iroh's path events are under `iroh::_events::path::*`).

**Connection diagnostics** (Settings > Advanced settings > Connection diagnostics,
`ui/settings/diagnostics_page.dart`) refreshes every 3 seconds. It shows the relay setting, the relay address in
use and whether it is connected; every device with its path (direct / relay / Bluetooth / offline) and round-trip
time; and the last 300 log lines, newest first. "Copy log" copies the last 1 MB of both log files. This page is
the one place where technical terms are shown to users.

## Platform integrations

Native code talks to Dart over four method channels:

| Channel | Platforms | Native side |
|---|---|---|
| `app.ferrybeam/desktop` | Windows, macOS, Linux | `windows/runner/desktop_integration.cpp`, `received_files.cpp`, `file_safety.cpp`; `macos/Runner/DesktopIntegration.swift`, `ReceivedFiles.swift`, `AppUpdater.swift`; `linux/runner/desktop_integration.cc`, `notifications.cc`, `autostart.cc`, `received_files.cc`, `file_safety.cc` |
| `app.ferrybeam/android` | Android | `MainActivity.kt`, `ReceivedFiles.kt`, `TransferService.kt` |
| `app.ferrybeam/ios` | iOS | `PhoneIntegration.swift`, `FilePicker.swift`, `SharedItems.swift`, `ReceivedFiles.swift`, `PushSupport.swift` |
| `app.ferrybeam/ble` | all five | `BleLink.kt`, `ble_link.cpp`, `BleLink.swift`; on Linux `linux/runner/ble_channel.cc`, which only passes calls and events between the channel and the bridge library's `rust/src/ble_linux.rs` (see [bluetooth.md](../architecture/bluetooth.md)) |

On Android, macOS and iOS, `nodeEnvironment` on the platform channel returns the data directory, device name, the
KEK and (on phones) the outbox directory before the node starts.

### Network changes

The core must be told when the network changes. Android forwards `ConnectivityManager` default-network callbacks
(`FerryBeamApp.watchNetwork`) through JNI; macOS and iOS run `NWPathMonitor` (`NetworkWatcher.swift`) and call the
bridge's exported C function `ferrybeam_network_changed` after a 0.5 s debounce. Both reach every live node's
`network_changed()` directly, without Dart. iOS also pokes the core when the app returns to the foreground and when
a wake push arrives. Windows and Linux rely on iroh's own route monitoring.

### Desktop shell (Windows, macOS, Linux)

- **Single instance.** A second launch brings the first instance's window forward and exits. On macOS the
  running instance must pass a code-signature check (same designated requirement); a program with only the same
  bundle ID does not count. On Linux the instance is the owner of the application ID on the session bus
  (`GApplication`). Only test builds with `--data-dir` may run several instances.
- **Close to tray / menu bar.** Closing the window keeps FerryBeam running (and receiving); the tray icon
  (Windows) or menu bar icon (macOS) brings it back or quits. On macOS, Settings… (⌘,) and Close Window (⌘W) are
  added to the menus with texts passed from Dart (`configureTray`). On Linux the tray icon is an AppIndicator
  (libayatana-appindicator), which needs a tray host on the desktop: Ubuntu, KDE, Xfce and Cinnamon have one,
  stock GNOME does not. The app has no "Quit" of its own, so a window hidden without a tray icon could never
  be quit: where no tray host is running at the moment the window is closed, closing it quits FerryBeam like
  any other program.
- **Start at login** is off by default and only set when the user turns it on in Settings: the
  `HKCU\…\Run\FerryBeam` value (`ferrybeam.exe --minimized`) on Windows, `SMAppService.mainApp` on macOS 13+ (the
  switch has no effect on macOS 12), `~/.config/autostart/app.ferrybeam.desktop` on Linux (the absolute path of
  the program with `--minimized`). Started this way, the window stays hidden; on Linux without a tray host it
  starts minimized instead.
- **Drag and drop, paste.** Files and folders dropped on the window or pasted (Ctrl+V / ⌘V, read with
  `pasteboard`) are staged in the composer and wait for Send, like files added with "+" (see "Picking files"
  below). A drop goes to the composer of the conversation on screen (`Composer.stageDropped`) when that composer
  can send. Without such a conversation (a narrow window showing only the list, or the read-only conversation of a
  device that has left), a drop is sent at once through `sendFromOutside`: straight to the only other device,
  otherwise to the device picked in the dialog. A paste takes, in this order: files copied in the file manager;
  text that is not blank (a spreadsheet puts a picture of copied cells on the clipboard too); a picture (a
  screenshot, "Copy image"). The picture is written to
  `<system temp>/ferrybeam-paste/<random>/image-YYYYMMDD-HHMMSS.png` (local time; on Linux under
  `$XDG_RUNTIME_DIR` when it is set, because `/tmp` is shared between users). On macOS and Linux `pasteboard`
  answers PNG, which is written as it is. On Windows the runner's `clipboardPng` first reads the registered `PNG`
  clipboard format (browsers, most current apps and FerryBeam's own "Copy image" put it there), which is written
  as it is and keeps transparency; without it, `pasteboard` answers a bitmap made from `CF_DIB`, converted to an
  opaque PNG (`pngFromBmp` in `clipboard_image.dart`). A picture that cannot be read counts as none. The staged
  picture is the app's copy (`SharedPayload.copies`): Send hands it over with `sendFilesMoving`, while files
  picked, dropped or pasted from the file manager are referenced where they are; "Remove", or leaving the box with
  it (opening another conversation, switching between the wide and the narrow layout), deletes its folder
  (`PlatformServices.discardCopies`, which deletes nothing outside the paste folder); what a closed or crashed app
  left there is swept at the next start like the phones' outbox. The kept copy of a sent picture can be saved,
  dragged out, opened with another app and shown in its folder like a received file (`keptFile` in
  `ui/files/file_kind.dart`).
- **Enter to send.** By default Enter sends and Shift+Enter starts a new line. With Settings > Messages > "Press
  Enter to send" off, Enter starts a new line and Ctrl+Enter (⌘+Enter on a Mac) sends. The composer takes the
  sending key in `_onKey` (`timeline_page.dart`) before the system's text input sees it and lets every other Enter
  through, which inserts the line break; while an input method is composing, every Enter belongs to it.

### Notifications

Notifications are shown only when the app is not in the foreground, one per conversation (replacing the previous
one for that conversation), titled with the sending device's name. Tapping opens that conversation; the target is
treated as untrusted input (`conversationFromTap` in `shell.dart` accepts only "All devices", the single
conversation, or a device ID this device knows).

Two settings shape them (Settings > Messages; `_onNotice` in `shell.dart`):

- **Notify about new messages** (computers, on by default): off, new messages and finished downloads notify
  nothing. Pairing requests and "Added …" still do. Phones leave this to the system's own per-app switch.
- **Show content in notifications** (computers and Android, on by default): off, the body is "New message" (or
  "N new messages" for several at once) instead of the text or file name, and a finished download shows the
  sending device instead of the file name; the title stays the device's name. Not on iPhone: the system's preview
  setting does this there, and notifications written by the notification service extension while the app is not
  running could not follow an app setting.

| Platform | How | Permission |
|---|---|---|
| Windows | Tray balloon (shown as a toast on Windows 10/11); `NIN_BALLOONUSERCLICK` reports the tap | none |
| Linux | `org.freedesktop.Notifications` on the session bus, called directly (`linux/runner/notifications.cc`); the default action reports the tap and carries the token that lets the window come forward on Wayland. The body is text from another device: it is escaped when the server says it reads markup. No server on the bus: nothing is shown | none |
| Android | Posted from Kotlin on channels `transfers` (foreground service, low importance), `arrivals`, `actions`; taps come back through an explicit, immutable `PendingIntent` carrying a random token from app-private storage, so forged launches are ignored | Android 13+: requested once another device is in the circle (`notification_permission.dart`) |
| macOS | `UNUserNotificationCenter`; taps through the delegate | requested the first time a notification is to be shown |
| iOS | Local notifications with a hidden-preview placeholder ("New item"), so lock screens with previews off never show file names or text | requested once another device is in the circle (`notification_permission.dart`, started by `ios_push.dart`) |

On Android and iOS the question comes right after the first pairing, or at launch when the device is already
paired; a device on its own is never asked, so a fresh install sees no dialog on launch. It is asked at most once
per run (again on the next change after a platform error). Android cancels a permission request made while another
permission dialog is on screen, so the notification and Bluetooth questions both go through
`AppController.systemDialog`, which shows one at a time in the order they were asked: at launch when already
paired, notifications first, then Bluetooth; a pairing that completes while the add-device page's Bluetooth dialog
is open asks for notifications after it is answered.

A tap that launches the app is stored natively and read with `takeNotificationTap` once Dart is ready.

### Sharing into FerryBeam

- **Android:** `MainActivity` handles `SEND` (text, one file) and `SEND_MULTIPLE`. It accepts only `content://`
  URIs from another app's provider (it refuses its own authority and anything starting with its package name),
  copies each item to `cache/outbox/<n>/<name>` (the grant only lasts while the activity lives) and drops a share
  whose files were all refused.
- **iOS:** a share extension (`ios/ShareExtension/`) copies the shared items into the App Group container
  (`ShareInbox/pending/<id>/`, renamed to `ready/<id>/` when complete, with a `share.json` manifest), then opens
  FerryBeam with `ferrybeam://share` (`ferrybeam-dev://share` for the test flavour). The URL carries no data, and
  `FlutterDeepLinkingEnabled` is false. The main app moves the files into `Library/Caches/outbox/<n>/` when it
  becomes active and passes them to Dart; leftovers in `pending/` older than an hour are deleted. The extension
  never loads the Rust core (memory limit, start time, and files must be served from the main app). If FerryBeam
  cannot be opened from the extension, it shows "Ready · open FerryBeam to send" and the share appears the next
  time the app opens. Images and videos are taken as original files, file URLs as files, web URLs and plain text
  as text; when files are present, text is dropped.
- **Both:** the shell waits for the node (`whenReady`) and then asks for confirmation ("Send to X?", or a device
  picker when there are several), as for any input without an explicit target. Cancel deletes the copies. When
  photos are among the files, the dialog has the "Send photos as originals" switch and the photos are prepared
  before sending (see "Preparing photos" below).

**Outbox cleanup** (`lib/state/outbox.dart`; on computers the same sweep at start covers the folder of pasted
pictures): copies made for sending live in the outbox until the core moves them into its storage on send. A picked
copy taken out of the send box, or still in it when the box goes away, is deleted with its folder
(`PlatformServices.discardCopies`, which deletes only a folder directly inside the outbox). A copy is deleted when
its item is deleted locally; "start again" clears the outbox; at each start, folders that no item references and
that have not changed for an hour are removed (the hour protects copies still being prepared). Copies are not
deleted when current members have downloaded them, as devices added later may still need them. iOS may purge
`Library/Caches` when storage is low; a file sent long ago and never downloaded can then become unavailable.

Picking files: the "+" button uses `file_selector` on desktops. On phones it opens a sheet "Photos / Files", drawn
by Flutter and the same on both: the system photo picker (Android's photo picker, `PHPickerViewController`; neither
needs a permission) or the file picker (`file_selector` on Android, the document picker on iOS), with the
selection copied into the outbox; photos are prepared right after picking (see below).

On every platform, files added with "+", dropped or pasted are staged in the composer (`Composer` in
`ui/timeline/timeline_page.dart`) and nothing is sent until Send. A staged file is either referenced where it is
(files a computer picked, was dropped or pasted from the file manager) or a copy the app owns (a phone's picked
files, a picture pasted from the clipboard). Send sends the referenced files (`send_files`), then the copies
(`sendFilesMoving`), then the text as its own message, all to where the conversation sends; whatever did not go
out goes back into the box. A staged picture shows a thumbnail and opens large when clicked or tapped
(`StagedPictureViewer` in `ui/files/image_viewer.dart`). Both are decoded only behind `safeToDecode`, like
received pictures, and the viewer offers nothing that acts on the picture, which is not a message yet.

**Preparing photos** (`PlatformServices.preparePhotos`; Android: `PhotoPreparer.kt`, iOS: `PhotoPreparer` in
`FilePicker.swift`). Photos picked with "+" > "Photos", and photos shared into FerryBeam from another app, are
converted before they are sent, so they open on any computer and website and are smaller.

Size limit, the same for every converted format: a picture whose short edge is over 1536 px is scaled down so that
its short edge is 1536 px; a smaller one keeps its size. A 4032 × 3024 photo becomes 2048 × 1536, a 12000 × 3000
panorama 6144 × 1536; a 1080 × 2400 screenshot and a 1080 × 12000 long screenshot keep their size.

| Picture (format read from its content) | Sent as |
|---|---|
| HEIC / HEIF | always JPEG, quality 80, within the size limit, named `<name>.jpg` (Android 9 and later) |
| JPEG with a short edge over 1536 px | JPEG scaled to the size limit, quality 80, same name; the original if that is not smaller in bytes |
| JPEG with a short edge of at most 1536 px | unchanged |
| PNG in which every pixel is fully opaque | JPEG, quality 80, within the size limit, named `<name>.jpg`; the original if that is not smaller in bytes |
| PNG with any pixel that is not fully opaque, animated PNG | unchanged |
| GIF, WebP, AVIF, RAW, video, other files | unchanged |

Transparency is judged from the decoded pixels, not from the PNG colour type: screenshots are often stored with an
alpha channel that is opaque everywhere. A picture that would need more than 100 million pixels in memory is sent
unchanged, so that a huge picture cannot exhaust the app's memory (iOS ends an app that uses too much instead of
reporting an error); a PNG counts at its full size, as it may be decoded whole, JPEG and HEIC at the target size.

Orientation is applied to the pixels, colours are converted to sRGB, capture time and camera settings are kept and
location is not (Android copies a fixed list of EXIF tags without the GPS ones; iOS carries the metadata over
without its GPS and IPTC parts). The converted file replaces the copy in the outbox; the photo library is never
touched. Whatever fails (a format the device cannot decode, no memory, a write error), the picked file is sent as
it is. Only the system's own image code is used (`ImageDecoder` and `ExifInterface` on Android, ImageIO on iOS), no
bundled codec. The native side writes one line per photo to the system log (logcat, the Xcode console) with
format, size in pixels and bytes before and after, or why it was kept (transparent, animated, too large, or the
converted file was not smaller). Every photo sent from "+" > "Photos" or a share also gets a line in the app's own
log (`preparePhotosForSending` in `lib/platform/photo_log.dart`), converted or not:
`photo picked: heic 2746 KB, sent as jpg 402 KB`, `... sent unchanged` or `... sent as original`. No file names
are logged, only the extension.

The sheet has a switch "Send photos as originals" below "Photos / Files", shown where `canPreparePhotos` is true
(phones); the "Send to X?" dialog of a share shows the same switch when a shared file is named `.jpg`, `.jpeg`,
`.heic`, `.heif` or `.png`. With it on, photos are sent exactly as they are. It is one choice, remembered
(`photosAsOriginals` in `ui-prefs.json`) and off on a new installation. "Files" never converts anything. A share
cannot tell where its files come from, so a large JPEG or an opaque PNG shared from a file manager is converted
like a photo unless the switch is on.

### Android foreground service

`TransferService` (type `dataSync`, not exported) runs while files are being prepared, uploaded or downloaded and
shows progress on the `transfers` channel; it stops when nothing moves. Since Android 15 a `dataSync` service may
run at most six hours in 24; on timeout it stops itself. Android refuses to start a foreground service while the
app is in the background; the failure is caught and logged. The service also holds the Wi-Fi multicast lock that
mDNS needs (`setMulticastLock`).

### iOS background time, push and the notification service extension

- **Background time.** On entering the background the app requests time with `beginBackgroundTask` (about
  30 seconds). It keeps it while transfers run (`setTransferStatus` from the shell) and returns it 5 seconds after
  the last transfer. When iOS suspends the app, partial downloads stay on disk and resume when the app returns.
- **Push registration.** After the node starts, `ios_push.dart` asks Swift for the APNs token
  (`PushSupport.swift`; no user prompt) and passes it to the core with the bundle ID as topic and the environment
  (`apns-sandbox` when the embedded provisioning profile says `development` or on the simulator, otherwise
  `apns`). The core registers it with the server ([server-api.md](../reference/server-api.md)).
- **Wake pushes** (`content-available`) call `NetworkWatcher.poke()` so the core reconnects, and complete after
  20 seconds. A wake push cannot start an app the user swiped away.
- **Mail pushes** are alerts with `mutable-content`. The notification service extension
  (`ios/NotificationService/`) opens the encrypted envelope embedded in the push (`p`, present when the envelope
  is at most 2250 bytes), checks every message signature, accepts only senders that are known members, and
  rewrites the alert as "device name: text" (text cut at 300 characters), a file name, or "N new messages", with a
  tap target. In every other case (no embedded envelope, keychain locked after reboot, unknown sender, only
  membership records or retractions) it leaves the generic "New item". The extension stores nothing.
- **Why no Rust in the extension.** The extension has a memory limit of about 24 MB and runs briefly; it only needs
  to open one envelope and verify signatures, so this is reimplemented in Swift with CryptoKit
  (`EnvelopeOpener.swift`, including a single-block BLAKE3 `derive_key` and a minimal protobuf reader). The two
  implementations are kept in step by a fixture: the core test `envelope_fixture_still_opens` writes and checks
  `crates/ferrybeam-core/tests/data/envelope-v4.json`, and `ios/NotificationService/check/check_opener.sh` checks
  the Swift code against it on a Mac. Run it whenever the envelope format changes.
- **Keys for the extension.** `envelopeOpenKey()` (the X25519 secret that opens envelopes for this device; it is
  also the Ed25519 signing scalar, so it is as sensitive as the device key) is stored with the members' names and
  this device's ID in one keychain item in the App Group access group (`NotificationKeyStore.swift`, shared by
  both targets), `AfterFirstUnlockThisDeviceOnly`, never synchronized, never in files or logs.

### Received files: preview, export and clipboard

Received files live inside the app's storage (see [file-transfer.md](../architecture/file-transfer.md)); the app
offers ways to look at them and to copy them out. `PlatformServices.setFilesRoot` is called once with
`<data dir>/files`, and every native method re-checks that a path, after resolving links, is a regular file under
that root and not a `.fbpart`. The one exception is a file sent from a computer (`LocalFile.own`): it is the
user's own file where they keep it, so preview and "open with" accept it outside the root; nothing else does.

| Action | iOS | macOS | Android | Windows | Linux |
|---|---|---|---|---|---|
| Preview | `QLPreviewController` (Markup disabled) | `QLPreviewPanel` showing an APFS clone in a temporary folder (Markup would otherwise write into the stored file) | `ACTION_VIEW` with a FileProvider URI | default program via `ShellExecuteEx`, after checking a ProgID exists with `AssocQueryString` | default program for the content type GIO finds (`g_app_info_get_default_for_type`), started through `GAppInfo` |
| Open with | system share sheet | app menu + "Other…" | system chooser | `SHOpenWithDialog` | `GtkAppChooserDialog` |
| Save | images/videos to Photos (add-only permission), others "Save to Files" | save dialog + native copy | images/videos to MediaStore `Pictures/FerryBeam`, `Movies/FerryBeam`; others `ACTION_CREATE_DOCUMENT` | save dialog + native copy | save dialog + native copy (default permissions, never the executable bit) |
| Drag out | — | `NSFilePromiseProvider`, copy only | — | `SHDoDragDrop`, copy only | — |
| Show in folder | — | `open -R` | — | `explorer.exe /select,` | `org.freedesktop.FileManager1.ShowItems`; if no file manager answers, the folder is opened |
| Copy image | PNG (longest side ≤ 4096) | PNG + TIFF | `content://` URI on the clipboard, no decoding | `CF_DIB` + registered `"PNG"` | image on the GTK clipboard, made from the PNG |

- Images are shown in the app only after their header has been read without decoding (`ui/files/safe_image.dart`);
  above 50 MB or 100 million pixels they go to the system preview instead.
- After a successful save, drag-out or copy-out, the app calls `mark_exported`; for files above 100 MB it offers to
  remove the stored copy (`delete_stored`).
- "Show in folder" (computers, in a received file's menu) selects the stored file in Explorer or Finder. It is
  offered only for the file FerryBeam keeps: a copy saved elsewhere is the user's and is not tracked, so there is
  no "show" for it after saving.
- **Windows dangerous types.** Files the system considers dangerous (`AssocIsDangerous`) or whose extension is on
  FerryBeam's own list (78 extensions in `ui/files/file_kind.dart` and `windows/runner/file_safety.cpp`, kept
  identical) are never opened by FerryBeam; the user is offered Save as… or Show in folder.
- **Linux dangerous types.** The same rule with its own list: programs, launchers (`.desktop`), scripts,
  packages, Windows programs (Wine may run them), remote-desktop connection files (`.rdp`, `.remmina`: opening
  one connects to the desktop it names and can share local folders with it) and disk images (`.iso`, `.img`:
  the desktop mounts them without asking), 41 extensions in `ui/files/file_kind.dart`
  (`linuxProgramExtensions`) and `linux/runner/file_safety.cc`, kept identical by
  `test/linux_program_extensions_test.dart`. The native side also looks at the content type GIO finds from
  the file's content, so a program or shell script without an extension is refused too. Text formats
  (Markdown, CSV, JSON, HTML ...) are documents: GIO calls every text type executable, so text types count
  only when listed. Linux has no "from the Internet" mark; a received file never has the executable bit.
- **Mark of the Web / quarantine.** The core marks received files (Windows `Zone.Identifier` with `ZoneId=3`,
  macOS `com.apple.quarantine`). Native copy-out keeps the mark (Windows writes it on the temporary file before the
  final rename; macOS uses `FileManager.copyItem`, which preserves the attribute). The app must never write the
  mark on stored files itself: writing an alternate data stream changes the modification time, and the core would
  then consider the file modified and stop serving it.
- File names for saving come from the stored file (sanitized by the core), never from the sender's declared name.
  Names shown in the UI use `FileItem.displayName`, which strips bidirectional control characters.
- Android's FileProvider (`${applicationId}.files`, not exported) exposes only `files/received/`, `files/sent/`
  and the cache's `update/` (a downloaded app update, [Updates](#updates)), and grants read access to one file
  per intent.

### Updates

The apps look for a newer version themselves (`state/update_controller.dart`, owned by `AppController` as
`updates`): 15 seconds after the node has started, then every 24 hours while the app runs, and when the app comes
to the front (a desktop window gets the focus, a phone app is opened again) and the last check is at least 4 hours
old. A check that fails says nothing and changes nothing, so no network and local-network-only use are unaffected.
"Check for updates automatically" in Advanced settings (`autoUpdateCheck`, on by default, never asked at first
launch) decides whether an ordinary update found by these checks is shown: with it off the checks still run, but
only an important or required update appears. An update found by "Check for updates" under Settings > About always
shows.

The check itself is in Rust (`ferrybeam_api::update`, reached through the bridge's free functions `check_update`,
`download_update` and `update_download_progress` in `app/rust/src/api/update.rs`; Dart sees them as
`UpdateService` in `platform/update_service.dart`). It fetches `https://dl.ferrybeam.com/latest.json`, verifies
its signature with the public key compiled into the bridge and returns this platform's release when its version
is higher than the app's own ([releasing.md](releasing.md#update-manifest),
[security.md](../architecture/security.md#app-updates)). The release carries what the manifest entry says about
it besides the package (`FbUpdate.notes`, `FbUpdate.urgency`):

- **Release notes**: plain text per language code, already cleaned in Rust. The app shows the notes in its own
  UI language, else the English ones, else none (`AppUpdate.notesIn`).
- **Urgency**: `normal`, `important` or `required`, computed in Rust from the entry's `important_below` and
  `required_below` and the app's own version.

The iPhone app asks the App Store instead (`check_app_store`, Apple's lookup at
`https://itunes.apple.com/lookup?bundleId=app.ferrybeam`): `latest.json` records an iPhone version when it is
uploaded to App Store Connect, which is days before the store has it. The store's version may have two parts
(`1.1` for the app's `1.1.0`); a missing third part counts as 0. The page to open is built from the answer's
numeric app ID as `https://apps.apple.com/app/id<ID>`, never taken from the answer as an address. When the store
has a newer version, the bridge also reads the signed `latest.json` and takes its `ios` entry's notes and
thresholds as far as the store's version allows (`ferrybeam_api::update::store_advice`). If the manifest cannot be
read or does not verify, that is logged in one line and the store's update is an ordinary one without notes.

How a copy is updated depends on how it was installed (`PlatformServices.updateMode`):

| Mode | Where | "Update" does |
|---|---|---|
| `install` | Windows, installed with the installer (an `unins000.exe` next to `ferrybeam.exe`) | downloads the new installer to `<temp>/FerryBeam-update/` with its size and SHA-256 checked, then starts it with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1`; the installer stops the app, replaces it and opens it again. The folder is emptied at the next start |
| `systemInstall` | Android installed from the APK | downloads the new APK to `<cache>/update/` with its size and SHA-256 checked, then hands it to the system's package installer (`ACTION_VIEW` on a `content://` address from the app's FileProvider, addressed to the system app that opens APK files, so that the system does not ask which app to use when another app opens them too; `MainActivity.installUpdate` accepts only an `.apk` directly in that folder). The system asks the user to install it, and the first time to allow FerryBeam to install apps (`REQUEST_INSTALL_PACKAGES`). The app does not wait: the update stays offered, and "Update" again hands the same file over without downloading it twice. If the installer cannot be started, the APK's address opens in the browser. The folder is emptied at the next start |
| `sparkle` | macOS, a copy that can replace itself (native `canSelfUpdate`: not on a read-only volume such as the disk image, not translocated, and Sparkle started) | the button says "Update" and hands over to Sparkle (`PlatformServices.updateApp`, `macos/Runner/AppUpdater.swift`), described below. Nothing shows in FerryBeam's own UI meanwhile |
| `download` | macOS, any other copy; Windows from the portable zip; Linux, every copy | the button says "Download" and opens the package's address in the browser (`PlatformServices.openUrl`, `https` only): the disk image, the portable zip, or on Linux the kind of package the copy was installed from. The Linux app installs nothing itself and never asks for administrator rights: a package next to the program says how the copy was installed in the one-line file `package` (`deb`, `rpm` or `tar`; `PlatformServices.linuxPackage`), and the update check asks for the manifest entry `linux`, `linux-rpm` or `linux-tar` accordingly (`linuxUpdatePlatform`; no file means `linux-tar`; an arm64 build reads `linux-arm64`, `linux-arm64-rpm` or `linux-arm64-tar`) |
| `store` | iOS | the button says "Update" and opens the app's page in the App Store (`PlatformServices.openUrl`; the native side opens only `https://apps.apple.com/…`), where the user updates it. iOS lets no app install anything itself |
| `none` | Android installed by Google Play (installer package `com.android.vending`) | no check and nothing on screen |

On a Mac, FerryBeam's own check decides whether an update is offered; Sparkle (2.10.1) only runs after the click.
`AppUpdater` creates an `SPUUpdater` with Sparkle's standard windows (`SPUStandardUserDriver`) on first use and
starts it once; if it does not start, the copy counts as unable to update itself (`download`). "Update" starts a
user-initiated check (`checkForUpdates`): Sparkle reads its appcast (`SUFeedURL` in `Info.plist`,
`https://dl.ferrybeam.com/macos/appcast.xml`), verifies the feed and the archive with `SUPublicEDKey` (the raw
Ed25519 key of `crates/ferrybeam-api/update-signing.pub.pem`, the key that signs `latest.json`; `update_test.dart`
checks that the two match), and shows its windows: the update found, the download, then quitting FerryBeam
(`NSApp` termination through Flutter's normal exit), replacing it and opening it again. Sparkle never checks by
itself: `SUEnableAutomaticChecks` is false and `AppUpdater` refuses any check that is not user-initiated
(`SURequireSignedFeed` and `SUVerifyUpdateBeforeExtraction` are on, and `SUSignedFeedFailureExpirationInterval`
is 0: an unsigned feed is never read). The channel call returns when Sparkle's
cycle ends, never when it quit the app to install: `finished` (no error: postponed, skipped, or to be installed
when FerryBeam quits) and `cancelled` (the user cancelled the installation or postponed its authorization) leave
the update offered; `notFound` (Sparkle's feed has no newer version) and `failed` (anything else, or the call
threw) open the package in the browser as `download` does, since the signed manifest said there is one. "Update"
again while Sparkle runs only brings its window forward; only the first call's outcome counts.

A newer version shows as a banner on the main screen (with the other banners, `HomeBanners`) and as the dot on
Settings. "Later" stores the version (`dismissedUpdate`); the banner and the dot return only for a later version,
while Settings > About keeps showing the update and its button. When the version has notes, the banner has
"What’s new" and About a "What’s new" row; both open the notes as plain selectable text in a scrollable dialog
(`ui/update_notes.dart`), never read as Markdown and without links. During an update the banner and the About row
show the download's progress; a failure offers to try again. On Windows "Installing" follows, and if the
installer has not closed the app two minutes after it was started, the update counts as failed. On Android the
system's own dialog follows instead: the user may decline it, and after an update the system closes the app
without opening it again.

An **important** update has a banner that says so and has no "Later"; it shows, with the dot, whatever
`dismissedUpdate` and the automatic-check switch say. A **required** update has no "Later" either, its banner says
that sending needs the update, and the app refuses to send until it is updated: `AppController.sendText` and
`sendFiles`, which every way of sending goes through (the send box, "+", paste, drops on the window, shares from
other apps, test hooks), throw `BackendException('update_required')` while `UpdateController.sendingBlocked`,
before anything reaches the core. The send box gives way to a notice (what was typed or staged stays in it), with
its own "Update" only where the banner is not on the same page (an open conversation on a phone); a drop or share
says the same in a snackbar, and the drop overlay says so. Receiving, downloads, history, settings and pairing are
unaffected, and the node keeps running. Deleting messages is not sending and stays possible.

The urgency of the last successful check is kept in `urgentUpdate` with the app version it was found for and the
version offered, never with the package's address or hash:

- At start, before any check of this run has worked, a remembered `urgentUpdate` of this app version puts the app
  in that state (banner, dot, refused sending) from the first frame, also when the check that follows fails.
- Every successful check replaces it: an important or required update is stored, anything else (an ordinary
  update, or none) removes it, so a threshold published by mistake can be taken back.
- A failed check keeps it.
- One of another app version (the user has updated since) counts for nothing and is removed at start.
- "Update" with only the remembered state runs a fresh, verified check first and continues with what it found;
  if that check fails, the banner says so and offers to try again.
- Where the app has no updates (`none`) it counts for nothing.

Builds with test hooks do not look for updates unless they are given `--update-url` and `--update-key-file`,
and then only at that address with that key. On iOS the address stands in for Apple's lookup, and the manifest is
read next to it, the address with its last path segment replaced by `latest.json`
(`http://127.0.0.1:8123/lookup` → `http://127.0.0.1:8123/latest.json`), verified with that key. On a Mac, Sparkle then reads the feed next to that manifest instead of `SUFeedURL`: the address with its last
path segment replaced by `macos/appcast.xml` (`http://127.0.0.1:8123/latest.json` →
`http://127.0.0.1:8123/macos/appcast.xml`, `UpdateSource.sparkleFeedUrl`, passed to `AppUpdater` as `feedUrl`
and returned from the delegate's `feedURLString(for:)`). Builds without test hooks always pass none. Sparkle still
verifies with the `SUPublicEDKey` in the app's `Info.plist`, so an end-to-end run with a test key needs a copy of
the test build whose `SUPublicEDKey` was replaced by the test key and that was then signed again.

## UI principles

FerryBeam is for people who know nothing about networks. Every rule below follows from that.

- **One good default everywhere, nothing to choose on first launch.** The app picks the connection; the user
  never selects a transport.
- **No jargon on main screens.** "Relay", "direct", "offline", "ticket", "LAN" do not appear outside Advanced
  settings and Connection diagnostics. Connection states are shown as "Connected", "Connected, slower" (relay and
  Bluetooth) and "Not connected"; a ticket is a "pairing code"; waiting files say they wait for "a faster
  connection" and offer "Send now (slower)".
- **The settings page** holds what decides how the app behaves on this device, in everyday words; no choice there
  can stop things from arriving. In order: **This device** (the device name, which opens the rename dialog; on
  computers "Start with Windows" / "Open at login"), **Files** ("Download automatically"; "When the connection is
  slow": ask above 1–100 MB, default 10 MB, don't ask, or always wait for a faster connection, with the shared
  relays' size cap stated in plain words), **Storage**, **Messages** (computers: "Press Enter to send" and "Notify
  about new messages"; computers and Android: "Show content in notifications"; the group is hidden on iPhone),
  **Appearance** (theme and language, each "Follow system" by default, applied at once), the **Advanced settings**
  row, and **About** (version and licences). A choice from a few fixed answers is a menu button on computers and
  Android and a row that opens a checkmark list on iPhone (`ChoiceSetting` in `settings_page.dart`).
- **Reset this device** (Advanced settings), after a confirmation that says what goes (history, settings, received
  files; files saved elsewhere stay): the settings pages close, the device leaves the user's other devices
  (`leave_circle`: the connected ones are told at once, the others through their mailboxes; a failure does not stop
  the reset), then the app shuts the node down, deletes the data directory and the outbox, forgets everything it had
  read from the old node, and starts again as a new device (`AppController.resetDevice`, then `resetDataAndRestart`,
  the same path the start page uses for a data directory it cannot open). The start screen shows meanwhile. The key
  that protects the identity in the system keychain is not touched; it protects the new identity. Without a data
  directory (the fake backend) it only leaves. The web version keeps it at the bottom of its settings page: a browser
  is often borrowed or shared, so there it is an everyday action.
- **Advanced settings** (one row in Settings, marked "Custom" when the connection server or the mailbox server is not
  the default, or "Check for updates automatically" is off) hold how devices connect and which servers they use, where a wrong choice can stop delivery: connection
  server (FerryBeam official relay, iroh public relay, custom relay with validation and "Test connection", or none /
  local network only; no "automatic"), then the mailbox and push server address (a separate server, said so on the
  page), the switch "Check for updates automatically" where the app has updates ([Updates](#updates)), one
  "Restore defaults" that resets all three, Connection diagnostics, and last, set apart, **Reset this device**
  (rarely wanted and final, so not on the main settings page). Changing the connection server or restoring the
  defaults restarts the network endpoint (confirmed first if transfers run). `connection_choice.dart` maps the server
  and the slow-connection rule to the core's settings and back, covering every combination the core can store.
- **Slow links never pop up.** A file above the threshold is held by the core; its entry explains that the
  connection is slow, estimates the time from the last measured speed, and offers "Send now (slower)",
  "Cancel" and "Change setting" (which opens the settings page, where the rule is). On the shared relays, files above the cap (`FB_RELAY_MAX_FILE_MB`, default
  100 MB, enforced by the core) cannot be sent at all. When every device that could serve the file (its sender
  and the other recipients that are still members) is a web browser, no faster connection will come: the entry
  says the other device is a web browser instead of suggesting the same Wi-Fi, never promises an automatic
  start, keeps "Send now (slower)" while the file waits, and says plainly when the file is over the cap (use the
  app on that device) or can never arrive because of the "direct connection only" setting.
- **Colour is for status only.** Structure is ink and fog grey; green / amber / blue / grey mean direct / relay /
  Bluetooth / offline, and progress bars take the colour of the current path. Each state also has its own shape
  (`ui/widgets/route_glyph.dart`): a solid line for direct, a dashed line through a server ring for relay, a
  dashed line through the Bluetooth rune, a short line to a hollow dot for offline. Tokens are in
  `theme/tokens.dart`.
- **Devices.** Every device is shown with an icon and a plain-words kind for its platform
  (`ui/widgets/platform_icon.dart`; `platformName` in `ui/devices/device_detail.dart`): Windows PC, Mac, Linux
  computer, Android phone or tablet, iPhone or iPad, command-line program, web browser (a globe). A platform name
  the app does not know (from a newer peer) shows as a command-line program. A web device (the web version in a
  browser) has no local network or Bluetooth path and is online only while its page is open, so its device page
  explains its slower connection and "not connected" without suggesting the same Wi-Fi or Bluetooth. This
  device's name can be changed from a pencil on its card on the Devices page, from its device page and from the
  settings page; all three open the same dialog, which quietly notes a name another device already has (it can
  still be saved).
- **Conversations.** With one other device, the home page is the conversation with it. With two or more, it is a list:
  "All devices" first, then each device by latest message, removed devices greyed out and read-only. A removed device
  that still has messages here keeps the list even when only one other device is left (`AppController.listMode`): its
  messages stay in its own greyed conversation instead of mixing into the one with the device that is left. "All
  devices" is then shown only if there are messages to all devices, and the list goes back to one conversation once
  the removed device's messages are deleted. A removed device's conversation can be deleted as a whole: "Delete
  conversation" under its read-only note asks first, then deletes every message in it on this device only
  (`AppController.deleteConversation`, one `delete` per message) and closes it. Phones push the conversation full
  screen; wide layouts (≥ 760 logical pixels) show list and conversation side by side. Entries are full-width cards
  (all devices belong to the same person), received ones filled, sent ones outlined, with delivery state under sent
  messages.
- **Pairing.** One "Add a device" page, the same on every platform: this device's QR code and text pairing code,
  plus scanning and pasting. Pairing merges the two devices' groups into one. The QR code rotates every 30 seconds while shown;
  the text code lasts 10 minutes. Only the beginning of the text code is rendered (the secret is within the last
  48 characters); the full code reaches only the clipboard.
- **iPhone look.** On iOS the app uses iOS-style alerts, switches, spinners, action sheets and check marks
  (`ui/widgets/adaptive.dart`; Flutter's `.adaptive` constructors are not used because they also change macOS).
- **Fonts.** Atkinson Hyperlegible Next and Mono, bundled (no download), chosen because they separate 0/O and
  1/l/I for reading device IDs. CJK text falls back to the system's Simplified Chinese UI font, preceded by its
  Japanese or Traditional Chinese UI font when the app is shown in that language (`FbType.fallbackFor`).

### Copy rules

All UI text is in `lib/l10n/app_en.arb`, `app_zh.arb`, `app_zh_Hant.arb` and `app_ja.arb`, plus the native strings (`*.strings` and `Info.plist`
on Apple platforms, `strings.xml` on Android). When adding or changing text:

- **Tone:** written, concise, neutral, in the style of Apple's and Microsoft's interfaces. No colloquialisms, no
  exclamation marks, no apologies.
- **Structure:** state the situation or result first, then what to do, as separate sentences. Errors use
  "Can't…" / "Couldn't…" (Chinese "无法…" / "…失败"). Confirmation titles are questions; the body states the
  consequences (what is deleted, whether it can be undone, what happens on the other device), which must never be
  cut for brevity.
- **Reference:** address the user as "you" sparingly. This device is "this device" ("this Mac", "this iPhone",
  "this computer" where specific); the other is "the other device", then "that device". Verbs: "select", never
  "tap" or "click".
- **Buttons:** 2–6 characters in Chinese / a short verb phrase in English. Text in narrow places (buttons, labels,
  subtitles) must not get longer when rewritten.
- **Chinese punctuation:** “” for UI element and device names; `>` for menu paths; a half-width space between
  Chinese and Latin letters or digits; `…` for ellipses.
- **Traditional Chinese:** follows the Simplified text sentence by sentence, in Taiwan's vocabulary (裝置, 設定,
  檔案, 傳送, 訊息, 網路, 連線); 「」 instead of “”; otherwise the Simplified Chinese rules.
- **Japanese:** polite です・ます form; buttons and menu items without 。; 「」 for UI element and device names;
  full-width 、。（）; a half-width space between Japanese and Latin letters or digits; `…` for ellipses.
- **English:** Apple HIG tone, US spelling, sentence case (proper names such as All Devices, Photos, Settings
  excepted), short declarative sentences, the typographic apostrophe `’` (also in test literals). Terms: device,
  pair / paired, pairing code, code (QR), message, image, item, slow / faster connection, relay (advanced only).
- Every error code has a localized sentence (`localizedError` in `ui/format.dart`); unknown codes show a generic
  sentence, and the raw code and message are behind "Details".
- Change all languages together, run `flutter gen-l10n`, and update English literals in `test/`.

## Localization

`l10n.yaml` generates the class `L10n` into `lib/l10n/gen/` from `app_en.arb` (the template), `app_zh.arb`, `app_zh_Hant.arb` and `app_ja.arb`. `app_zh_Hant.arb`
must have every key: its generated class extends the Simplified one, so a missing key silently shows Simplified.
After editing an ARB file run `flutter gen-l10n` in `app/` (builds also regenerate it, since `generate: true` is
set). Material's own strings come from `GlobalMaterialLocalizations.delegates` of the `material_ui` package, not
from `flutter_localizations`. The language follows the system unless one is chosen under Settings > Appearance
(`UiPrefs.language`); test builds' `--locale=zh|zh-Hant|en|ja` overrides both. Following the system, the app shows
the first of the system's languages that it has, else English. Chinese with the `Hant` script, or of Taiwan, Hong
Kong or Macau without a script (as Windows and Linux report it), is Traditional Chinese; any other Chinese is
Simplified (`resolveLocales` in `lib/l10n/language.dart`, used both by `MaterialApp` and by `shownLanguage`, which
names the shown language for fonts and release notes: `en`, `zh`, `zh-hant`, `ja`). Native strings (permission texts, share extension, notification placeholder, Android notification
channels) are localized in the platform resource files for English, Simplified Chinese, Traditional Chinese and
Japanese and always follow the system language. Android keeps Traditional Chinese in `values-b+zh+Hant`: since
Android 7.0 a bare `values-zh` means Simplified and is never used for a Traditional locale.

## Launch parameters and test hooks

Builds for users accept exactly one parameter: `--minimized` (used by the login item; starts without showing the
window). Everything else exists only when the app is built with `--dart-define=FB_TEST_HOOKS=true`
(`lib/dev/flags.dart`, `kTestHooks`). Without it every guarded branch is a constant `false` and the AOT compiler
drops the code and its strings; environment variables such as `FERRYBEAM_DATA_DIR` are not read either. The native
sides derive the same switch from the dart-defines: Android `BuildConfig.FB_TEST_HOOKS` (from `build.gradle.kts`),
the Windows and Linux runners' `FB_TEST_HOOKS` macro (from their `CMakeLists.txt`), and the `dev` flavour on Apple
platforms. **Test builds are separate apps** (`app.ferrybeam.dev`, "FerryBeam Dev", with their own data, keychain
items and notification channels) and must never reach users. A test build refuses to start under the production
ID on every platform, and Android also refuses a normal build under the test ID
([platform-notes.md](platform-notes.md)).

Parameters are passed on the command line (Windows, macOS, Linux), as the intent extra `fb_args` split on whitespace
(Android), or after `--` with `devicectl … process launch` (iOS; relative paths resolve inside the app container).

| Parameter | Effect |
|---|---|
| `--locale=zh\|zh-Hant\|en\|ja`, `--theme=light\|dark\|system` | override the language / theme chosen in Settings (or the system's) |
| `--tab=0\|1\|2` | first page: messages / devices / settings |
| `--open=diagnostics\|add` | open Connection diagnostics / Add a device after start |
| `--backend=fake` (or `FERRYBEAM_BACKEND=fake`), `--script=off` | use FakeBackend; turn off its demo script |
| `--data-dir=PATH` (or `FERRYBEAM_DATA_DIR`) | separate data directory; also lifts the single-instance rule |
| `--device-name=NAME` | device name on first start |
| `--log=DIRECTIVES` | extra tracing filter directives |
| `--update-url=URL`, `--update-key-file=PATH` | look for updates in this manifest (`https`, or `http` on a loopback address) and verify it with this PEM public key; without both, a test build never looks for updates |
| `--shot=PNG`, `--shot-delay-ms=N`, `--quit-after-shot`, `--shot-dir=DIR` | the app renders itself to PNG (not a screen capture); `--shot-dir` at milestones |
| `--window=WxH` | Windows and Linux only: logical window size |

Test hooks (`lib/dev/test_hooks.dart`) drive unattended runs and print `FB_TEST …` lines to the debug output /
logcat, and to `--test-log=PATH`:

| Hook | Effect |
|---|---|
| `--ticket-out=PATH` | write a text pairing code to a file after start |
| `--join=CODE` / `--join=@PATH` | pair with that code |
| `--auto-accept` | accept pairing requests after 1.5 s; only together with `--data-dir` |
| `--auto-download` | download every file left undownloaded; answer slow-link questions with yes |
| `--update-now` | as soon as the update check finds a newer version, start the update the way "Update" on the banner does (needs `--update-url` and `--update-key-file`) |
| `--send-text=TEXT`, `--send-file=PATH` (repeatable), `--send-generated=NAME:MiB:SEED` | send once a member is connected; generated files are deterministic (`tool/make_test_file.dart` makes the same bytes) |
| `--send-to=NAME\|ID` | send only to that device |
| `--send-delay=S`, `--send-rounds=N`, `--send-interval=S` | idle first, then repeat sends |
| `--policy=default\|direct_only\|offline` | change the relay policy / slow-link rule before pairing |
| `--remove-peer-after=S` | remove the first connected member after S seconds |
| `--log-timeline` | log every new timeline item |
| `--autostart=on\|off` | set or clear the login item and print the result |
| `--save-received-to=DIR`, `--open-received=NAME`, `--dialog-choice=NAME=reveal\|save\|cancel\|free\|keep` | exercise save, open and the resulting dialogs without a person |
| `--reset-after-downloads=N` | clear the data and start again after N downloads (`0`: at once) |

To confirm that hooks are compiled out rather than merely inactive, search release artifacts for strings that only
hook code contains (`FB_TEST`, `auto-accept`, `send-generated`, `ticket-out`, `TestHooks`, `FakeBackend`): the
Android `libapp.so` and Windows `data/app.so` of normal builds must not contain any. Debug builds are JIT and
always contain all source. The build and test scripts that use these hooks are described in
[testing.md](testing.md).

## Dependencies

| Package | Use | Why this one |
|---|---|---|
| `material_ui` | widgets | Material lives in its own package from Flutter 3.50; also provides `GlobalMaterialLocalizations` |
| `cupertino_ui` | iOS-style alerts, switches, spinners (iPhone only) | already a dependency of `material_ui` |
| `flutter_localizations`, `intl` | localization | standard |
| `flutter_rust_bridge` 2.13.0 | Rust bridge | pinned; must match the codegen and the crate version |
| `freezed_annotation` (+ dev `freezed`, `build_runner`) | Dart classes for Rust enums with data | required by the codegen |
| `ferrybeam_bridge` (path `rust_builder`) | builds and bundles the Rust library | cargokit plugin generated by flutter_rust_bridge |
| `qr` | QR matrix | pure Dart; drawn with a small `CustomPainter` instead of a UI package |
| `mobile_scanner` | QR scanning on Android and iOS | actively maintained, bundled ML Kit model works offline |
| `file_selector` | pick files, folders, save location | maintained by the Flutter team, all platforms |
| `desktop_drop` 0.8.x | drag and drop on desktops | 0.9 needs `cross_file ^0.4`, which conflicts with `file_selector` |
| `pasteboard` | file lists and pictures from the desktop clipboard | Flutter's `Clipboard` handles text only |
| `crypto` | SHA-256 in test-hook logs | compiled out of normal builds |

Written natively instead of using plugins:

- **Windows tray, window, single instance, autostart:** `tray_manager` / `window_manager` depend on a fast-moving
  native layer built through build hooks, and `launch_at_startup` is unmaintained; each feature is a few dozen
  lines of Win32 in the runner.
- **Linux tray, single instance, autostart, notifications, file actions:** the same reasoning; GTK, GIO and
  GDBus are already there, and the only added library is libayatana-appindicator3 for the tray icon (with its
  libdbusmenu and libayatana-indicator dependencies; packages must depend on them).
- **Linux Bluetooth:** Rust in the bridge crate with `bluer`, BlueZ's own Rust library (BSD-2-Clause; it
  links `libdbus-1`), instead of a third Bluetooth implementation in C++ over raw D-Bus.
- **Notifications:** `flutter_local_notifications` needs ATL on Windows (not in the default Build Tools workload)
  and cannot drop its Windows part; Windows uses tray balloons, other platforms native code.
- **Android share target, foreground service, multicast lock, notification permission:** the plugins' AGP 9
  support varied, and the foreground service must be under the app's control.
- **Mac updates:** Sparkle is a Swift package of the macOS runner (`AppUpdater.swift`), not reached through a Dart
  plugin: FerryBeam's own signed check decides whether an update is offered, and Sparkle only installs it. See
  [platform-notes.md](platform-notes.md#macos).
