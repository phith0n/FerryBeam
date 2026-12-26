# Platform notes

What a developer needs to know before touching one of the five app platforms or the web version: build quirks, permissions and
manifest entries, entitlements, networking behaviour that differs per OS, where data lives, and pitfalls that
have already cost time. Setting up a toolchain is covered in [getting-started.md](getting-started.md); the app's
structure in [app.md](app.md); test scripts in [testing.md](testing.md); signing for release and store submission
in [releasing.md](releasing.md); Bluetooth specifics in [bluetooth.md](../architecture/bluetooth.md).

## All platforms

- **Test builds are separate apps.** Builds with `FB_TEST_HOOKS=true` use the ID `app.ferrybeam.dev` and the name
  "FerryBeam Dev", with their own data directory, keys, notification channels and (on Apple platforms) App Group.
  They can be installed next to the normal app. Never install, clear or launch the normal `app.ferrybeam` from
  test automation on a device someone uses daily.
- **Stored data outlives updates.** A change to the database layout or a stored format must keep an installed
  user's data (see [getting-started.md](getting-started.md)). The app's start page offers "Clear this device's
  data and start again" only as the last resort when the node cannot open its data (damage, or a database from a
  newer version).
- **The bridge crate builds per target.** cargokit compiles `app/rust` for every architecture the Flutter build
  asks for. Debug builds compile Rust without `--release` (slow transfers); measure speed with release or profile
  builds only.
- **Never store absolute paths that include an app container** (iOS changes the container path on every update).
  The core stores file locations relative to the data directory, which the app passes in at each start.

## Windows

| Item | Value |
|---|---|
| Data directory | `%LOCALAPPDATA%\FerryBeam` (known-folder API; `FerryBeam-dev` for test-hook builds, which are the separate app "FerryBeam Dev"); received files under `files\received\` |
| Identity key | DPAPI, current user |
| Runner | `windows/runner/` (C++, compiled with `/W4 /WX`) |
| Native code | `desktop_integration.cpp` (tray, single instance, autostart, notifications, channel `app.ferrybeam/desktop`), `received_files.cpp` (preview, open with, copy out, drag out, copy image, read a pasted PNG), `file_safety.cpp` (dangerous types, Mark of the Web), `ble_link.cpp` (Bluetooth), `wifi_link.cpp` (Wi-Fi link) |

Build quirks:

- **Plugin symlinks.** Without Windows Developer Mode, a non-admin user cannot create symlinks and
  `flutter pub get` fails with "Building with plugins requires symlink support". Run
  `app/tool/link_windows_plugins.ps1` (it creates directory junctions instead) and `pub get` again; repeat
  whenever the plugin list changes, and in every new worktree (first `pub get` fails but writes
  `.flutter-plugins-dependencies`, then run the script, then `pub get`).
- **Stale CMake cache.** If the repository was moved, `build/windows/x64` keeps the old path and
  `flutter build windows` reports "Unable to generate build files". Delete that directory.
- **ATL.** `flutter_local_notifications` needs ATL (`atlbase.h`), which the default Build Tools C++ workload lacks.
  FerryBeam does not use it; notifications are tray balloons written in the runner.
- **Header order.** Include `<windows.h>` before `<shellapi.h>`.
- **Test-hook switch in C++.** Flutter writes the dart-defines (each base64-encoded) into
  `windows/flutter/ephemeral/generated_config.cmake`; `runner/CMakeLists.txt` matches
  `base64("FB_TEST_HOOKS=true")` and defines the `FB_TEST_HOOKS` macro. Without it, `--data-dir` cannot bypass the
  single-instance check and `--window=` is ignored. The macro also reaches `Runner.rc`, which gives the test build
  the icon `resources/app_icon_dev.ico` (amber, as on the other platforms; written by `tool/make_icons.ps1`) and
  the name "FerryBeam Dev".
- **Bridge library loading.** `main.dart` loads `ferrybeam_bridge.dll` from the program's folder explicitly; never
  rely on flutter_rust_bridge's default search, which starts in the current directory.

Runtime behaviour and pitfalls:

- **Single instance** uses a named mutex; a second launch hands over to the running instance and exits.
- **Firewall.** The first time a new executable path listens, Windows asks whether to allow it. Without an allow
  rule, inbound LAN connections are silently blocked, and devices on the same network fall back to the relay.
  Keep test executables at paths that already have rules.
- **Network changes** are picked up by iroh's own route monitor; the app does not forward them.
- **Opening files.** On Windows 11, `ShellExecuteEx` for a file with no associated program succeeds and starts the
  "How do you want to open this file?" picker (even with `SEE_MASK_FLAG_NO_UI`), and with `SEE_MASK_NOASYNC` it
  blocks the UI thread. Check for a ProgID with `AssocQueryString(ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_PROGID)`
  first (`ASSOCSTR_COMMAND` fails for Store apps).
- **Dangerous types.** `AssocIsDangerous` misses about 30 executable or system-changing types (`.msix`, `.appx`,
  `.jar`, `.py`, `.rdp`, `.themepack`, `.diagcab`, `.xll` …), so FerryBeam adds its own list of 78 extensions,
  kept identical in `file_safety.cpp` and `lib/ui/files/file_kind.dart`. `tool/test_windows_native.ps1` unit-tests
  it.
- **Mark of the Web.** Writing any alternate data stream (such as `Zone.Identifier`) updates the file's
  modification time. The core writes the mark before recording a received file's time; the app must never add it
  to stored files. Copies saved by the app get the mark on a temporary file before the final rename. FAT32 / exFAT
  cannot hold the mark; saving still succeeds.
- **COM.** The runner initializes COM with `OleInitialize` (needed for drag-out with `SHDoDragDrop`).
- **Bluetooth.** No permission exists for desktop programs. `GattServiceProvider.StopAdvertising` also withdraws
  the GATT service and breaks connected centrals; a Windows peripheral cannot drop a connected central; links where
  the PC is the peripheral are much slower from phone to PC. Native logs go to `OutputDebugString` (DebugView,
  prefix `[ferrybeam ble]`). Details in [bluetooth.md](../architecture/bluetooth.md).
- **Wi-Fi link.** Windows drops a client of the temporary network after two minutes unless the program holds a
  `WiFiDirectConnectionListener` and the `WiFiDirectDevice` of every connection request for as long as it hosts.
  Native logs have the prefix `[ferrybeam wifi]`.
- **Windows PowerShell 5.1** reads `.ps1` files without a BOM as the ANSI code page (use UTF-8 with BOM for files
  with non-ASCII text) and treats `’` (U+2019) as a quote character.

## Linux

| Item | Value |
|---|---|
| Application ID | `app.ferrybeam`; test-hook builds `app.ferrybeam.dev` ("FerryBeam Dev"), chosen in `linux/CMakeLists.txt` |
| Oldest system | Ubuntu 22.04 (GTK 3.24.33, GLib 2.72, glibc 2.35); the code uses nothing newer |
| Data directory | `$XDG_DATA_HOME/app.ferrybeam`, by default `~/.local/share/app.ferrybeam` (`app.ferrybeam.dev` for test-hook builds); created with mode 0700 |
| Identity key | the core's plain key file, mode 0600 |
| Runner | `linux/runner/` (C++ in GTK's C style, compiled with `-Wall -Werror`) |
| Native code | `my_application.cc` (window, single instance, launch arguments), `desktop_integration.cc` (channel `app.ferrybeam/desktop`, tray, close button), `notifications.cc`, `autostart.cc`, `received_files.cc`, `file_safety.cc`, `ble_channel.cc` (channel `app.ferrybeam/ble`, glue to `app/rust/src/ble_linux.rs`) |
| Bluetooth | BlueZ over D-Bus, in the bridge library ([bluetooth.md](../architecture/bluetooth.md)) |
| Packages | `.deb`, `.rpm`, `.tar.gz` from `app/tool/package_linux.sh`; installed in `/opt/ferrybeam` |
| Updates | the app offers the download of the package kind it was installed from; it installs nothing itself |

Build quirks:

- **A Linux host is needed.** From a Windows or Mac checkout, `app/tool/linux_docker.sh` copies the checkout
  into a Docker volume and builds in an Ubuntu 22.04 image ([getting-started.md](getting-started.md#the-app)).
  It converts CRLF line ends back on the way in: cargokit's shell scripts do not run with them.
- **Test-hook switch in C++.** As on Windows, the Flutter tool writes the dart-defines (each base64-encoded,
  comma-separated) into `linux/flutter/ephemeral/generated_config.cmake`; `linux/CMakeLists.txt` matches
  `base64("FB_TEST_HOOKS=true")`, sets the application ID and defines the `FB_TEST_HOOKS` macro.
- **`set(APPLICATION_ID "app.ferrybeam")` stays a plain line.** The Flutter tool reads the ID out of
  `linux/CMakeLists.txt` with a regular expression; the test-hook value is set by a second line below it.
- **Bridge library loading.** `main.dart` opens `lib/libferrybeam_bridge.so` next to the program by absolute
  path.
- **Icons.** The bundle's `data/icons/<application ID>.png` is the Mac app's 256-pixel icon (the amber one for
  test-hook builds), installed by CMake; the window, the tray icon and notifications use it.

Runtime behaviour and pitfalls:

- **Wayland and X11.** Both are supported; no X11-only call is made. On Wayland a program may bring its window
  forward only with an activation token. GTK passes on the one a second launch carries; a click on a
  notification brings its own (`ActivationToken`), which the runner hands to the window before presenting it.
  The window's icon on Wayland comes from an installed desktop file named after the application ID, not from
  the program.
- **Tray host.** The tray icon needs a StatusNotifierItem host (the bus name `org.kde.StatusNotifierWatcher`),
  which stock GNOME lacks. The runner watches that name; what the close button and `--minimized` do without it
  is described in [app.md](app.md#desktop-shell-windows-macos-linux).
- **Notifications** go straight to `org.freedesktop.Notifications`. Notification servers differ in whether
  the body is markup; the runner asks once (`GetCapabilities`) and escapes only then. GNOME names and draws a
  notification after the installed desktop file that the `desktop-entry` hint (the application ID) points
  to. Without that file, a notification from a FerryBeam whose window is hidden is headed "Unknown" with a
  generic icon, and the dock shows a generic icon too: a package must install `<application ID>.desktop`.
- **A window that comes back from the tray** (Wayland). Hiding a window destroys its surface and showing it
  makes a new one. Flutter draws on a subsurface of the window's surface and looks for a new parent when its
  widget is mapped or given a size; GTK maps the widget before it makes the window's new surface, and a
  window that returns at its old size is not given a size again, so the view stays empty (the background
  colour of the view) until the user resizes the window. `fb_desktop_integration_show_window` therefore queues
  a resize for every widget of a window it shows from hidden.
- **Impeller is off.** `my_application.cc` calls `fl_dart_project_set_enable_impeller(project, FALSE)`, so
  the Linux app draws with Skia. With Impeller (Flutter's default on Linux) and the virtual graphics card of a
  VMware or VirtualBox guest with 3D acceleration (the `vmwgfx` driver, Mesa's SVGA3D), frames reach the window
  with only the app's background colour in them: every time after maximizing, often after the window comes
  back from the tray, on Wayland and through XWayland alike
  ([flutter#192915](https://github.com/flutter/flutter/issues/192915)). With Skia every frame is right on the
  same card, with 3D acceleration still in use. Release builds ignore `FLUTTER_ENGINE_SWITCHES`, so this cannot
  be left to an environment variable. Flutter's own `FLUTTER_LINUX_RENDERER=software` is no alternative: the
  app aborts at start with it while Impeller is on. When moving to a newer Flutter, check whether the opt-out
  still exists and whether that issue is fixed.
- **Autostart.** GLib refuses to start an autostart entry whose program path contains `%`, although the
  entry's quoting is correct; such an install simply does not start at login.
- **Network changes** are picked up by iroh's own route monitor; the app does not forward them.
- **Nothing is started through a shell.** Files and addresses are opened with `GAppInfo` and `GFile` objects;
  no file name or address is ever part of a command line.
- **Packages** (`app/tool/package_linux.sh`, sources in `linux/packaging/`). The `.deb` and the `.rpm` put
  the bundle in `/opt/ferrybeam`, `app.ferrybeam.desktop` in `/usr/share/applications` and the icon in every
  size of the Mac icon set under `/usr/share/icons/hicolor` (the 1024-pixel one is installed but not in
  hicolor's index, so nothing looks it up). They have no maintainer scripts: the distribution's own triggers
  refresh the desktop and icon caches. Removing a package never touches `~/.local/share/app.ferrybeam`. The
  `.tar.gz` holds one folder `FerryBeam/` with the bundle, a desktop file with a relative `Exec` and the icon;
  nothing is installed, so a copy run from it has no desktop file the desktop knows (see Notifications).
  Each package leaves the file `package` (`deb`, `rpm`, `tar`) next to the program for the update check. The
  script refuses a test-hook bundle and a bundle built as another version.
- **Package dependencies** are written by hand (`linux/packaging/control`, `ferrybeam.spec`): GTK 3,
  libayatana-appindicator3, `libdbus-1` (Bluetooth), the C and C++ runtime (glibc 2.34 or later), and EGL and
  GLES, which Flutter opens at run time through libepoxy, so `ldd` never shows them. Ubuntu 24.04 renamed the
  GTK package to `libgtk-3-0t64`; the `.deb` names both (`libgtk-3-0t64 | libgtk-3-0`). The `.rpm` requires
  library names, not package names, so one file serves Fedora and openSUSE. The `.deb` is compressed with xz:
  Debian's dpkg reads zstd only since Debian 12.
- **Bluetooth** needs BlueZ 5.76 or later for more than one device connected in at a time, and BlueZ
  advertises with the adapter's fixed address (both in [bluetooth.md](../architecture/bluetooth.md),
  "Limitations"). Building needs `libdbus-1-dev`.
- **Firewall.** Ubuntu's firewall is off by default; where one is on (firewalld on Fedora), inbound LAN
  connections follow its zone rules, and devices on the same network fall back to the relay when it blocks
  them.

## Android

| Item | Value |
|---|---|
| IDs | `app.ferrybeam`; test build `app.ferrybeam.dev`. Kotlin package and `namespace` are `app.ferrybeam` in both. |
| SDK levels | `compileSdk`, `targetSdk`, `minSdk` from the Flutter defaults (36 / 36 / 24). Bluetooth needs Android 12 (API 31). |
| Data directory | app-private `files/ferrybeam`; KEK in `files/kek.bin`, wrapped by the Keystore alias `ferrybeam_kek_wrap` (`ferrybeam_dev_kek_wrap` for the test build) |
| Native code | `FerryBeamApp.kt` (library load, notification channels, network callback), `NativeBridge.kt` (JNI), `MainActivity.kt` (channel `app.ferrybeam/android`, shares, notifications, node environment), `KeyVault.kt`, `TransferService.kt`, `ReceivedFiles.kt`, `BleLink.kt`, `WifiLink.kt` |

Manifest (`android/app/src/main/AndroidManifest.xml`):

| Entry | Why |
|---|---|
| `INTERNET` | networking (Flutter adds it only to the debug manifest) |
| `ACCESS_NETWORK_STATE` | iroh reads the active network's DNS servers |
| `ACCESS_WIFI_STATE`, `CHANGE_WIFI_MULTICAST_STATE` | Wi-Fi multicast lock for mDNS |
| `CHANGE_NETWORK_STATE` | asking the system to join a computer's temporary network ([wifi-link.md](../architecture/wifi-link.md)); granted at install |
| `POST_NOTIFICATIONS` | arrivals and transfer progress (requested on Android 13+ once another device is paired; see [app.md](app.md#notifications)) |
| `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_DATA_SYNC` | `TransferService` (type `dataSync`, not exported) |
| `CAMERA` (feature optional) | scanning pairing QR codes |
| `REQUEST_INSTALL_PACKAGES` | a copy installed from the APK hands a downloaded, verified update to the system's package installer ([app.md](app.md#updates)); the system still asks the user each time, and once to allow FerryBeam as a source. Google Play restricts this permission: a build for Play must not declare it |
| `BLUETOOTH_SCAN` (`neverForLocation`), `BLUETOOTH_ADVERTISE`, `BLUETOOTH_CONNECT`, feature `bluetooth_le` optional | Bluetooth links; no location permission is ever requested |
| `allowBackup="false"` | the device identity must not be restored onto another device |
| `SEND`, `SEND_MULTIPLE` intent filters on `MainActivity` | share target (text, one file, several files) |
| FileProvider `${applicationId}.files` (not exported, grants per URI) | hands one received file at a time to other apps, and a downloaded update to the system's package installer; `res/xml/file_paths.xml` exposes only `files/received/`, `files/sent/` and the cache's `update/` |

The only exported components are the launcher/share activity and, from plugins, `ProfileInstallReceiver`, which
requires the `DUMP` permission. There are no deep links.

Native library and networking:

- **Library load and JNI context.** iroh's DNS resolver reads the system DNS servers through JNI
  (`ConnectivityManager.getLinkProperties()`), which needs a JavaVM and a Context. Loading the `.so` through Dart
  FFI alone neither runs `JNI_OnLoad` nor provides a Context. So `FerryBeamApp.onCreate()` (the Application, not
  the Activity, so it also works when no UI exists) calls `System.loadLibrary("ferrybeam_bridge")` and then
  `NativeBridge.installContext(applicationContext)`; Rust (`app/rust/src/android.rs`) creates a global reference
  and calls `iroh::dns::install_android_jni_context`. Kotlin and Dart share the same loaded library and its
  statics. Do not copy the `JNI_OnLoad` example from iroh's docs: its `reserved` pointer is null, not a Context.
- **`panic = "unwind"`.** Without an installed JNI context iroh falls back to default DNS by catching a panic;
  `panic = "abort"` would crash instead.
- **DNS without a network.** With no active network the resolver logs
  `failed to read system DNS configuration, using fallback` and continues.
- **Network changes.** netwatch's route monitor is a stub on Android, so iroh never notices a network change by
  itself. `FerryBeamApp.watchNetwork()` registers `registerDefaultNetworkCallback` and forwards `onAvailable`,
  `onLost` and `onLinkPropertiesChanged` through JNI to every node's `network_changed()`. Kotlin also logs
  `network changed (…)`, because at app start the Rust logger may not be ready yet.
- **Interface enumeration.** netdev tries netlink first and falls back to `getifaddrs`; netwatch runs
  `/system/bin/ip route` to find the default route.
- **mDNS** needs a `WifiManager.MulticastLock`, taken at startup (`setMulticastLock`).
- **Local network permission.** FerryBeam targets API 36 and does not request Android 17's
  `ACCESS_LOCAL_NETWORK` runtime permission. Raising `targetSdk` requires checking whether LAN connections then need
  it.

Background work:

- A foreground service cannot be started while the app is in the background
  (`ForegroundServiceStartNotAllowedException`); `TransferService.update` catches it. Since Android 15 a `dataSync`
  service may run six hours in any 24; `onTimeout` stops it.
- There is no push on Android: a stopped app does not receive anything until it runs again.

Shares and intents:

- Only `content://` URIs from another app's provider are accepted. `adb shell am start` cannot grant access to
  MediaStore or external-storage document URIs, cannot send a URI list, and files pushed to
  `/sdcard/Android/data/…` belong to the shell; share flows with real content must be checked by hand.
- Flutter logs "Intent verification failed … will be IGNORED in release builds" for intents from other apps; that
  applies to Flutter's own intent handling only. FerryBeam reads share intents in Kotlin.

Test build (`app.ferrybeam.dev`):

- `android/app/build.gradle.kts` sets `applicationId` from the `FB_TEST_HOOKS` dart-define (no product flavours:
  with flavours, a plain `flutter build apk` no longer finds its output). With hooks it adds `src/hooks/res` (name,
  amber icon) to the build types' resources. A Gradle check fails the build if "dev ID ⇔ hooks" does not hold, and
  `FerryBeamApp` exits with status 78 at runtime if `BuildConfig.FB_TEST_HOOKS` and the installed package
  disagree; `main.dart` checks again.
- Authorities and the Keystore alias follow the application ID, so the two apps share nothing.
- Activities must be named in full: `am start -n app.ferrybeam.dev/app.ferrybeam.MainActivity` (`.MainActivity`
  would expand to the non-existent `app.ferrybeam.dev.MainActivity`). Pass launch parameters with
  `--es fb_args "…"` (values cannot contain spaces).
- `pm list packages app.ferrybeam` matches both packages (substring match).
- Release builds cannot be inspected with `run-as`.

Build quirks:

- **Kotlin incremental cache across drives.** When the project and the pub cache are on different Windows drives,
  Kotlin's incremental compilation fails ("Could not close incremental caches"); `android/gradle.properties` sets
  `kotlin.incremental=false`.
- **Extra ABIs.** cargokit always adds the emulator ABIs (x86, x86_64) to debug builds and runs
  `rustup target add` for them on first use. Build with `--target-platform android-arm64` for devices.
- **cargokit's Groovy Gradle script** works unchanged with AGP 9 under the template defaults
  (`android.newDsl=false`, `android.builtInKotlin=false`).
- **Size.** A release APK for arm64 alone is about 52 MB; a debug APK with three unoptimized ABIs is far larger.
- **Signing.** Release builds are signed with the key named in `android/key.properties` (not in the repository);
  without that file they fall back to the local debug key, and APKs from different machines then cannot replace
  each other. See [releasing.md](releasing.md).
- **Logs.** Filter logcat by the app's UID (`adb logcat --uid=<uid>`; get it with `pm list packages -U`), since the
  PID changes on restart. FRB's logger is capped at `Info` so JNI traces do not flood logcat.

## macOS

| Item | Value |
|---|---|
| Deployment target | macOS 12.0 (start at login needs 13) |
| Data directory | `~/Library/Application Support/FerryBeam` (`FerryBeam-dev` for the test flavour; directory mode 0700, `identity.key` 0600) |
| Identity key | KEK in the login keychain, service `<bundle ID>.identity-kek` |
| Native code | `MainFlutterWindow.swift`, `AppDelegate.swift`, `DesktopIntegration.swift` (channel `app.ferrybeam/desktop`: single instance, menu bar icon, notifications, login item, node environment), `KeyVault.swift`, `NetworkWatcher.swift`, `ReceivedFiles.swift`, `AppUpdater.swift` (Sparkle), `BleLink.swift` (identical to the iOS copy) |
| Updates | Sparkle 2.10.1, Swift package; settings in `Runner/Info.plist` (`SUFeedURL`, `SUPublicEDKey`, `SUEnableAutomaticChecks`, `SURequireSignedFeed`, `SUSignedFeedFailureExpirationInterval`, `SUVerifyUpdateBeforeExtraction`) |
| Bridge | `rust/src/apple.rs`: C entry points `ferrybeam_network_changed` and `ferrybeam_log`, called through `dlsym` |

Sandbox and signing:

- **Not sandboxed, Hardened Runtime on, no exceptions.** The core reads and writes files by path across restarts
  (files being sent are served from their original location until every device has them); a sandboxed app loses
  access to those paths on restart. The release entitlements file is empty; debug adds only `allow-jit`. The Mac
  App Store would require the sandbox (security-scoped bookmarks or copying into the container); distribution is
  with a Developer ID instead.
- **`get-task-allow`.** Signing with a development certificate injects it (it lets other processes of the same user
  attach a debugger, and notarization rejects it). Release and Profile set `CODE_SIGN_INJECT_BASE_ENTITLEMENTS = NO`;
  check with `codesign -d --entitlements -`.
- **Team ID.** The ID in parentheses in a certificate name ("Apple Development: Name (XXXXXXXXXX)") is a personal
  ID; the team ID is the certificate's OU field. Set `DEVELOPMENT_TEAM` to the latter.
- **Data protection keychain needs a provisioning profile.** With only a development certificate, the keychain
  answers `-34018` (`errSecMissingEntitlement`), even with an App Group. That is why the KEK is in the login
  keychain, guarded by the checks described in `macos/Runner/KeyVault.swift` (only the login keychain, access list
  trusting exactly FerryBeam's designated requirement, partition exactly FerryBeam's team, no UI).
- **Changing the kind of signing identity locks out the key.** The access list stores FerryBeam's designated
  requirement. A development build's requirement names its certificate; a Developer ID build's names the team. A
  build signed with another development certificate, or with Developer ID instead of Apple Development (or the
  reverse), cannot read the existing KEK and the node does not start (`keychain_unavailable`). On a development
  machine, delete the keychain item and the data directory and pair again. See [releasing.md](releasing.md#macos).
- **Process-wide keychain interaction.** `KeyVault` switches keychain UI off for the whole process
  (`SecKeychainSetUserInteractionAllowed(false)`) while it works; any future keychain user in the process must
  coordinate with its lock.
- `SecTrustedApplicationCopyRequirement` is exported by Security.framework but missing from the public headers;
  it is called through `dlsym`, and its absence means refusal. Keychains created with `security create-keychain`
  are an old format without partitions, so the partition checks can only be exercised in the login keychain.

Build quirks:

- **Linker flags for the Rust framework.** cargokit's podspec does not declare the system libraries the static Rust
  library needs. `macos/Podfile` `post_install` adds `-framework SystemConfiguration -framework Security
  -framework CoreFoundation -framework Foundation -liconv` (find the list with
  `cargo rustc --lib --crate-type staticlib -- --print native-static-libs`).
- **SPM and CocoaPods mixed.** Plugins come through Swift Package Manager; only `ferrybeam_bridge` uses CocoaPods.
  The warning that it does not support SPM is expected.
- **Sparkle.** A remote Swift package (`https://github.com/sparkle-project/Sparkle`, exact version 2.10.1) in
  `Runner.xcodeproj`, product `Sparkle` linked into the Runner target; Xcode embeds `Sparkle.framework` (with its
  `Autoupdate` tool and `Updater.app`) in `Contents/Frameworks` and signs the framework with the app. The helpers
  inside it keep Sparkle's own ad-hoc signature in a build made by hand, which is enough to run it on the Mac
  that built it; the release workflow signs each of them with Developer ID
  ([releasing.md](releasing.md#macos)). The package is a binary framework: resolving it downloads it from
  GitHub, and `Package.resolved` records the version. FerryBeam is not sandboxed, so Sparkle's XPC services are
  not enabled (`SUEnableInstallerLauncherService` and the others are absent from `Info.plist`); the framework
  still contains them unused.
  Nothing reports a new Sparkle version or a security advisory for it: look at its releases when preparing a
  FerryBeam release.
- **Keychain question at the first build.** Before it downloads Sparkle, Xcode looks for a `github.com` password
  in the keychain; where one is stored for another program, macOS asks whether `xcodebuild` may read it, and the
  build waits for the answer without saying so. The package is public and needs no password: resolving once with
  `xcodebuild -resolvePackageDependencies -packageAuthorizationProvider netrc -workspace Runner.xcworkspace
  -scheme Runner -derivedDataPath ../build/macos` (in `app/macos`) downloads it without the keychain, and later
  builds find it there.
- **Quarantined Flutter SDK.** A Flutter SDK installed from a download carries `com.apple.quarantine`; macOS then
  refuses to load `gen_kernel_aot.dart.snapshot` and cargokit's tool build hangs or fails. Remove the attribute
  from the SDK (`xattr -dr com.apple.quarantine <flutter>`), again after Flutter upgrades.
- **Universal binary.** Release builds are arm64 + x86_64; cargokit runs `rustup target add x86_64-apple-darwin`
  on first use. A clean release build takes 15–20 minutes.
- **Test flavour.** Xcode cannot see dart-defines, so the test build is the Flutter flavour `dev`: scheme `dev`,
  configurations `Debug-dev`, `Release-dev`, `Profile-dev`, mapped in the Podfile, bundle ID `app.ferrybeam.dev`,
  icon set `AppIcon-dev` (the normal icon on an amber `#B45309` background, as on Android).
  Build with `flutter build macos --flavor dev --dart-define=FB_TEST_HOOKS=true`. If `FBDirectoryName` in
  `Info.plist` is missing or not a plain name, the directory falls back to `FerryBeam` for the normal ID and
  `FerryBeam-<bundle ID>` otherwise.
- **App delegate.** Do not call `super.applicationDidFinishLaunching` (`FlutterAppDelegate` does not implement it).
- **Hidden start.** An engine created by `FlutterViewController(project:)` runs only once the view is shown, so a
  hidden start (`--minimized`, login item, handover to another instance) would never start the node. The window
  creates a `FlutterEngine` and runs it first, then attaches the view controller.
- **Handover exit.** A second instance that handed over exits with `exit(0)`; `NSApp.terminate` would wait for
  Flutter's exit handshake.

Runtime behaviour:

- **Local network.** `Info.plist` declares `NSLocalNetworkUsageDescription` and `NSBonjourServices`
  (`_ferrybeam._udp`). The core's mDNS opens its own UDP 5353 socket, which the local network permission governs.
- **Network changes.** `NWPathMonitor` reports path or interface changes (not the initial one); after a 0.5 s
  debounce the bridge's `ferrybeam_network_changed` reaches every node. iroh also watches routes on macOS.
- **Quarantine.** The core sets `com.apple.quarantine` on received files and folders it creates for them. The app
  does not set `LSFileQuarantineEnabled`, which would mark every file the app writes, the database included.
  `FileManager.copyItem` keeps the attribute unchanged; `copyfile(COPYFILE_ALL)` rewrites it.
- **Quick Look Markup** writes back to the previewed file and the macOS SDK has no switch to disable it, so
  previews show an APFS clone in `$TMPDIR/FerryBeam-preview/`, removed afterwards and at the next start.
- **Notifications** ask for permission the first time one is to be shown.
- **Firewall and permissions** granted to a signed build persist across rebuilds signed with the same certificate;
  unsigned builds are asked again after every build.
- In zsh, `log` is a builtin; use `/usr/bin/log show` / `log stream` by full path.

## iOS

| Item | Value |
|---|---|
| Deployment target | iOS 15.0, iPhone only (`TARGETED_DEVICE_FAMILY = 1` in every target) |
| Targets | Runner, ShareExtension, NotificationService |
| Data directory | `Library/Application Support/FerryBeam` in the app container (excluded from backups); outbox `Library/Caches/outbox/` |
| Identity key | KEK in the data protection keychain, access group `<team>.<bundle ID>` (`FBKeychainAccessGroup` in `Info.plist`) |
| Native code | `AppDelegate.swift`, `SceneDelegate.swift`, `PhoneIntegration.swift` (channel `app.ferrybeam/ios`, background time), `KeyVault.swift`, `NetworkWatcher.swift`, `FilePicker.swift`, `SharedItems.swift`, `ReceivedFiles.swift`, `PushSupport.swift`, `BleLink.swift` |
| App Groups | `group.app.ferrybeam`, `group.app.ferrybeam.dev` (`$(FB_APP_GROUP)`): share extension inbox and the notification extension's keychain item |

`Info.plist` of Runner: `NSLocalNetworkUsageDescription`, `NSBonjourServices` (`_ferrybeam._udp`),
`NSBluetoothAlwaysUsageDescription`, `NSCameraUsageDescription`, `NSPhotoLibraryAddUsageDescription` (add-only),
`UIBackgroundModes` = `remote-notification` only, the URL scheme `ferrybeam` / `ferrybeam-dev` (opened by the share
extension), `FlutterDeepLinkingEnabled = false`. `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace` are
deliberately absent, so FerryBeam's storage does not appear in the Files app. Runner's entitlements:
`aps-environment` and the App Group. `ios/Runner/PrivacyInfo.xcprivacy` declares required-reason APIs: file
timestamps (C617.1, 3B52.1), disk space (E174.1) and system boot time (35F9.1, used by `BleLink.swift`). When the
core starts using another such system call, re-check the binaries' imports with `nm -u` and update the manifest.

Networking:

- **No mDNS.** The core's mDNS opens a UDP 5353 multicast socket, which on iOS needs Apple's
  `com.apple.developer.networking.multicast` entitlement; FerryBeam does not have it, so `main.dart` sets
  `enableMdns: false` on iOS. Consequences: with internet access, devices still learn each other's LAN addresses
  through the relay and connect directly on the same Wi-Fi; without internet, a first pairing works (the pairing
  code carries addresses) and later connections work while the other device keeps its address; if its address
  changes and there is no internet, they cannot find each other (Bluetooth still can, in the foreground).
- **Local network permission prompt.** iroh's port mapper (UPnP / PCP / NAT-PMP) probes the gateway as soon as the
  endpoint binds, which would raise the prompt on the first launch, before any pairing. The bridge therefore sets
  the core's `enable_portmapper` to false on iOS; the prompt appears when FerryBeam first reaches another device on
  the same Wi-Fi. Without port mapping the iPhone relies on hole punching alone (the other device may still map a
  port on its router). If the user declines, devices on the same Wi-Fi connect through the relay.
- **Network changes.** `NWPathMonitor` as on macOS; `NetworkWatcher.poke()` additionally re-checks connections when
  the app returns to the foreground and when a wake push arrives.

Background and Bluetooth:

- The app gets about 30 seconds of background time (`beginBackgroundTask`), kept while transfers run and returned
  5 seconds after the last one; then iOS suspends it and transfers resume on return. Longer background transfers
  would need another mechanism.
- Bluetooth works only in the foreground: there is no Bluetooth background mode, so a suspended app neither
  advertises nor scans.
- Wake pushes do not start an app the user swiped away; mail pushes still show their alert.

Build quirks:

- **libc pin.** From libc 0.2.190, `in6_ifreq`, `RTM_*` and `RTAX_*` are declared for `target_os = "macos"` only, so
  `netdev` 0.48.1 and `netwatch` 0.20.3 (used by iroh) do not build for iOS. `app/rust/Cargo.toml` depends on
  `libc = "=0.2.189"`, which also holds `mio` at 1.2.4. Remove the pin once netdev and netwatch release fixes and
  iroh picks them up, then `cargo update` and build `aarch64-apple-ios`. The root workspace is not built for iOS
  and has no pin; building the core alone for iOS would hit the same problem.
- **Linker flags.** As on macOS plus `-framework Network` and `-lresolv`, in `ios/Podfile` `post_install`. When iroh is
  upgraded, compare them with what `--print native-static-libs` lists: `cargo check` does not link, so only a full iOS
  build shows a missing one.
- **Template.** Flutter 3.50's iOS template uses UIScene (`SceneDelegate`) and the implicit engine; plugins use
  SPM, `ferrybeam_bridge` uses CocoaPods (the SPM warning is expected).
- **Test flavour.** Scheme `dev`, configurations `Debug-dev` / `Release-dev` / `Profile-dev`
  (`Flutter/*-dev.xcconfig` include the CocoaPods `-dev` configurations), Swift condition `FB_DEV_FLAVOR`, bundle ID
  `app.ferrybeam.dev`, icon set `AppIcon-dev` (amber background, as on Android). The test flavour disables auto-lock
  while in the foreground.
- **Launch arguments.** Flutter does not pass process arguments to `main(args)` on iOS. In the dev flavour only,
  `PhoneIntegration.swift` reads `ProcessInfo` (dropping the `--` that `devicectl` passes through) and hands them to
  Dart. The working directory is `/` and `HOME` is empty for Dart, so path parameters are resolved against the app
  container (`NSHomeDirectory()`). Normal builds do not contain this code (the build script fails if
  `NSHomeDirectory` appears in Runner's imports).
- **Stale DerivedData.** "Entitlements file … was modified during the build" after switching branches is fixed by
  `xcodebuild -workspace ios/Runner.xcworkspace -scheme Runner -configuration Release clean`. Do not set
  `CODE_SIGN_ALLOW_ENTITLEMENTS_MODIFICATION`.

Signing prerequisites (details in [releasing.md](releasing.md)):

- Automatic signing with the team in the Xcode project. Because of the App Groups and push, the wildcard
  provisioning profile is not enough: explicit App IDs are needed for `app.ferrybeam`,
  `app.ferrybeam.ShareExtension`, `app.ferrybeam.NotificationService` and the same three under
  `app.ferrybeam.dev`, with App Groups `group.app.ferrybeam` / `group.app.ferrybeam.dev` and Push Notifications.
  Xcode creates them when it is signed in to the team's account and builds with `-allowProvisioningUpdates`.
- Development-signed iOS builds always carry `get-task-allow`; Xcode does not allow removing it under a
  development profile. Distribution profiles do not include it.
- Development builds register for the APNs sandbox; App Store builds use production APNs, which the server must
  be configured for.

Device and simulator pitfalls:

- **`devicectl … process launch --console`** shows no Flutter output (release logs go to os_log) and has been seen
  to get the app killed about a second after launch. Use `--test-log` files, or Flutter's bundled
  `idevicesyslog -u <UDID> -p Runner` (with `DYLD_LIBRARY_PATH` set to the bundled libimobiledevice libraries; it
  never exits by itself).
- **Files pushed with `devicectl device copy to`** into a directory devicectl created are not writable by the app
  (`Permission denied`); push only into directories the app created.
- `devicectl` calls can hang (first launch of a fresh install, `--terminate-existing` on another session's
  process). Run them with a timeout, then check `devicectl device info processes`; end a stuck process with
  `process terminate --pid … --kill`. Keep the phone unlocked with the app in the foreground while testing.
- Only one process of an app runs on a phone; launching with `--terminate-existing` ends any other session's run.
- **The simulator cannot exercise the notification service extension:** `xcrun simctl push` hands the
  notification straight to Notification Center without the extension. Use a real push through the APNs
  development environment.
- **Share extension.** iOS hides FerryBeam from the share sheet when more than 100 attachments are shared (the
  activation rule's limit). The extension opens the app with `UIWindowScene.open(url)` (with
  `NSExtensionContext.open` as a second attempt), not through the responder chain.
- The simulator runs debug builds only. Use the pasteboard (`xcrun simctl pbcopy`, with `LANG=en_US.UTF-8` for
  non-ASCII text) to enter pairing codes, because the simulator's default input method composes typed text.

## Browser

The web version ([web.md](web.md)) is a full device in a dedicated Web Worker. It is not a Flutter build; the
"All platforms" notes above about app IDs and the bridge crate do not apply.

- **Requirements.** A secure context (HTTPS, or `localhost` in development), WebAssembly in a module worker, the
  origin private file system with synchronous access handles in workers, IndexedDB, Web Crypto, Web Locks,
  WebSocket and `fetch`. The page checks all but the access handles before it starts (otherwise "update this
  browser"); the worker checks those and fails with `unsupported`. Recent Chrome, Edge, Firefox and Safari have them.
- **Storage and eviction.** Everything the device keeps (identity, database, received and sent files) is in the
  site's storage: the origin private file system and one IndexedDB database. Clearing the site's data, or the
  browser evicting it, loses the device: the next start creates a new one, which must be paired again, and the
  other devices should remove the old one. The page asks for persistent storage (`navigator.storage.persist()`) once
  the device has other devices; whether it is granted is the browser's decision (Chrome decides by itself, Firefox
  may ask the user). The space a site may use is a share of the disk the browser chooses.
- **Online only while open.** The device runs only while its page is open. A tab in the background keeps running,
  but browsers may slow its timers or, to save memory, discard it; a discarded or closed tab is an offline device
  until the page is opened again. The QR code is not shown, and no new one is made, while the page is hidden.
  There are no notifications.
- **One tab.** The worker holds a Web Lock for the device; a second tab says the device is open elsewhere and takes
  over when the first one closes.
- **Private windows.** The device and everything it received disappear when the private window closes. Some
  browsers do not offer the storage the device needs in a private window at all; the page then says the browser is
  not supported.
- **Older builds.** Apps and CLIs built before the `web` platform existed show a web device as `cli`.
- **Tested.** Chrome. Not yet checked: Safari and Firefox (their storage quotas, eviction and background-tab
  behaviour differ most).
