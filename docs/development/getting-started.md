# Getting started

This guide is for contributors setting up a development machine: the tools and versions FerryBeam builds
with, how to put them on `PATH`, how to build each part of the repository, the commands you will run every
day, and the conventions every change follows. Testing is covered in [testing.md](testing.md) and release
builds in [releasing.md](releasing.md).

## Repository layout

| Path | What it is |
|---|---|
| `crates/ferrybeam-core` | The core library shared by every client: identity, device roster, messaging, file transfer, connectivity, server client, SQLite storage. The UI talks to it only through the `Node` facade ([core-api.md](../reference/core-api.md)). |
| `crates/ferrybeam-cli` | The command-line client `ferrybeam` ([cli.md](../reference/cli.md)); `smoke/smoke.py` is its end-to-end smoke test. |
| `crates/ferrybeam-api` | HTTP API types, request signing and an async client for the server (no iroh dependency). |
| `crates/ferrybeam-server` | The server: device registration, encrypted text mailbox, push / wake, admission callback for the relay ([server-api.md](../reference/server-api.md)). |
| `crates/ferrybeam-web` | The core built as WebAssembly for a browser worker, with the interface the web page's backend calls and the browser key protector; `build.sh` builds it. |
| `web/` | The web page (Vite, TypeScript, Preact) and the page's side of its backend ([web/README.md](../../web/README.md)). |
| `app/` | The Flutter app for Windows, Android, macOS and iOS ([app.md](app.md)). |
| `app/rust` | The `flutter_rust_bridge` glue crate `ferrybeam_bridge`. **Not part of the root Cargo workspace.** |
| `deploy/` | Dockerfile and Compose files for the relay and server ([deployment.md](../operations/deployment.md)). |
| `scripts/` | Environment loading and firewall scripts for development machines. |

How the parts fit together is described in [architecture/overview.md](../architecture/overview.md).

## Prerequisites

| Tool | Version used | Needed for |
|---|---|---|
| Rust (rustup, stable) | 1.100 | Everything. Edition 2021. |
| Flutter (stable, includes Dart) | 3.50 / Dart 3.14 | The app. `app/pubspec.yaml` requires Dart `^3.14.0`. |
| `flutter_rust_bridge_codegen` | 2.13.0 exactly | Regenerating the Dart bindings. Must match the `flutter_rust_bridge` version pinned in `app/pubspec.yaml` and `app/rust/Cargo.toml`: `cargo install flutter_rust_bridge_codegen --version 2.13.0 --locked`. |
| Python 3 | any recent | CLI smoke test and the macOS / iOS end-to-end scripts (standard library only). |
| Docker | any recent | Local server stack (optional). |
| **Android** | | |
| Android SDK | platform 36, build-tools 36.x, platform-tools | Android builds and `adb`. |
| Android NDK | 28.2.13676358 | Building the Rust core for Android. |
| JDK | 21 | Gradle 9.5 / AGP 9.3.1 (the app compiles for Java 17). |
| `cargo-ndk` | 4.x | The Android cross-check of the core (`cargo install cargo-ndk`). |
| **Apple** (macOS host only) | | |
| Xcode | 26.3 (iOS SDK 26.2) | macOS and iOS builds. Deployment targets: macOS 12.0, iOS 15.0. |
| CocoaPods | 1.17 | The bridge library is integrated as a CocoaPod (other plugins use Swift Package Manager). |
| **Windows** | | |
| Visual Studio 2022 Build Tools | C++ desktop workload (MSVC 14.4x) | Windows builds, and on Windows also for compiling build scripts and proc macros of every Rust target. |
| **Linux** (Linux host, or Docker on any host) | | |
| clang, CMake, Ninja, pkg-config | Ubuntu 22.04's or newer | Linux builds. |
| `libgtk-3-dev`, `liblzma-dev`, `libstdc++-12-dev`, `libayatana-appindicator3-dev`, `libdbus-1-dev` | Ubuntu 22.04's or newer | The Flutter Linux runner, FerryBeam's tray icon, and Bluetooth (the `bluer` crate links `libdbus-1`). |
| `dpkg-deb`, `rpmbuild` (package `rpm`) | Ubuntu 22.04's or newer | The Linux packages (`app/tool/package_linux.sh`). |
| Docker | any recent | Building and testing the Linux app from Windows or macOS (`app/tool/linux_docker.sh`); the image in `app/tool/linux/Dockerfile` holds everything above. |

No `protoc` is needed: wire messages are defined with `prost` derive macros in Rust.

Rust targets are added on demand: the Flutter build (through cargokit) runs `rustup target add` for the
Android ABIs it builds (in debug builds it also builds the x86 / x86_64 emulator ABIs) and for
`x86_64-apple-darwin` (macOS release builds are universal). Add `aarch64-linux-android` yourself if you run
the Android cross-check before any Android app build.

The pinned dependency versions that matter most are `iroh` 1.7.0 (TLS backend `ring`, so no NASM / CMake is
needed) and `flutter_rust_bridge` 2.13.0. `app/rust/Cargo.toml` also pins `libc` to 0.2.189 so that iroh's
network crates compile for iOS; see [platform-notes.md](platform-notes.md).

## Loading the environment

The toolchain does not have to be on the system `PATH`. The scripts in `scripts/` set `PATH`, `JAVA_HOME`,
`ANDROID_HOME` / `ANDROID_SDK_ROOT` and `ANDROID_NDK_HOME` / `ANDROID_NDK_ROOT` (newest NDK found under the
SDK) for the current shell. Source one before running any command in this guide:

| Script | Shell | Notes |
|---|---|---|
| `scripts/env-macos.sh` | zsh / bash on macOS | Assumes the Homebrew layout: `android-commandlinetools` cask as the SDK root, rustup in `~/.cargo`, a JDK 21 found by `/usr/libexec/java_home -v 21`. Puts the SDK's `adb` ahead of any other copy. The macOS build scripts in `app/tool/` source it themselves. |
| `scripts/env.sh` | Git Bash on Windows | See below for tool locations. |
| `scripts/env.ps1` | PowerShell on Windows | Same as `env.sh`. Dot-source it: `. scripts\env.ps1`. |
| `scripts/dev-firewall.ps1` | PowerShell, as administrator | Optional, Windows only. `-Apply` turns off the "a new app was blocked" prompt (every freshly compiled test binary would trigger it), allows LAN-only inbound traffic for the FerryBeam GUI and CLI executables at fixed paths under a list of checkout directories, and removes allow rules left behind by earlier prompts. `-Revert` undoes it. Edit the list of checkout roots in the script to match where your clones live, then re-run `-Apply`. Loopback traffic is never blocked, so same-machine tests work without it; LAN tests against a phone need it. |

On Windows the scripts find the tools in this order: `scripts/env.local.ps1` (PowerShell) or `scripts/env.local.sh`
(Git Bash) if it exists, then variables already set in the environment, then default locations (Android Studio's
SDK in `%LOCALAPPDATA%\Android\Sdk`, rustup in `~/.cargo`). The local files are git-ignored and hold one
computer's paths:

```powershell
# scripts/env.local.ps1
$env:ANDROID_HOME = 'D:\tools\android-sdk'
$env:JAVA_HOME = 'C:\Program Files\Zulu\zulu-21'
$env:FLUTTER_ROOT = 'D:\tools\flutter'                # its bin directory goes on PATH
$env:PROTOC = 'D:\tools\protobuf\bin\protoc.exe'
$FbExtraPaths = @('D:\tools\adb\platform-tools')     # optional; put ahead of everything else
```

```bash
# scripts/env.local.sh
export ANDROID_HOME='D:/tools/android-sdk'
export JAVA_HOME='C:/Program Files/Zulu/zulu-21'
export FLUTTER_ROOT='D:/tools/flutter'
export PROTOC='D:/tools/protobuf/bin/protoc.exe'
FB_EXTRA_PATHS='/d/tools/adb/platform-tools'          # optional, colon-separated
```

## First-time setup notes

- **Windows without Developer Mode.** Flutter creates symbolic links for Windows plugins, which needs Developer
  Mode or an elevated shell. Without it, run `flutter pub get` once (it fails but writes the plugin list),
  then `powershell -File app\tool\link_windows_plugins.ps1` (creates directory junctions instead), then
  `flutter pub get` again. Repeat whenever the plugin list changes.
- **macOS with Flutter from Homebrew.** If the Flutter SDK carries the `com.apple.quarantine` attribute,
  cargokit cannot run its build tool and the build fails after a long wait. Clear it with
  `xattr -dr com.apple.quarantine <flutter-sdk>`; this may be needed again after a Flutter upgrade.
  `app/tool/build_test_hooks.sh` checks for this up front.
- **macOS signing.** Builds are signed with an "Apple Development" certificate from your keychain; the team is
  set in the Xcode projects. A stable signing identity keeps macOS firewall, local-network and keychain
  approvals across rebuilds. See [releasing.md](releasing.md#apple-signing).
- More build-system pitfalls per platform are collected in [platform-notes.md](platform-notes.md).

## Getting the code and building

```sh
git clone <repository-url> ferrybeam
cd ferrybeam
```

### Rust crates

The root `Cargo.toml` is a workspace of the crates under `crates/` (`app/` is excluded). From the
repository root:

```sh
cargo build -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo build --release -p ferrybeam-cli        # target/release/ferrybeam(.exe)
cargo build --release -p ferrybeam-server     # target/release/ferrybeam-server
```

### The browser module

`crates/ferrybeam-web` is the core for a browser (`wasm32-unknown-unknown`), with the interface the web page's
backend calls. One command builds the WebAssembly module and its JavaScript glue into `web/core-pkg/` (not checked
in), where the page's build picks them up, and prints the size:

```sh
crates/ferrybeam-web/build.sh                 # as shipped (also: npm run build:core in web/)
crates/ferrybeam-web/build.sh --dev-tools     # with the core's log in the worker's console and the
                                              # file system self-test; never for a shipped build
```

It needs the Rust target (`rustup target add wasm32-unknown-unknown`), the `wasm-bindgen` CLI in the version of the
`wasm-bindgen` crate in `Cargo.lock`, and a clang that can target WebAssembly for the C code (SQLite, ring). Apple's
clang cannot; the script finds Homebrew's LLVM (`brew install llvm`) by itself, elsewhere set
`CC_wasm32_unknown_unknown` and `AR_wasm32_unknown_unknown`. The build uses the `web-release` profile of the root
`Cargo.toml` (optimised for size).

The page itself, its builds and how to run it against a local device are described in
[web/README.md](../../web/README.md). `npm run dev:core` there runs the real backend in the development server;
with a `--dev-tools` package, `await ferrybeam.selfTest()` in the page's console checks the browser's file system
layer of the core ([overview.md](../architecture/overview.md#files-in-a-browser)).

### The app

All app commands run in `app/`. The Rust side of the app is built automatically by `flutter build` / `flutter
run` through cargokit (`app/rust_builder`), into `app/rust/target`. Because `app/rust` has its own empty
`[workspace]`, run Cargo commands for it from inside `app/rust`, not from the repository root.

```sh
cd app
flutter pub get

# after changing anything under app/rust/src/api (generates lib/src/rust/ and app/rust/src/frb_generated.rs)
flutter_rust_bridge_codegen generate
# after changing an .arb file under lib/l10n
flutter gen-l10n
```

Per platform (each only on a host that can build it):

| Target | Command | Output |
|---|---|---|
| Windows | `flutter build windows --release` | `build\windows\x64\runner\Release\` |
| Android | `flutter build apk --release --target-platform android-arm64` | `build/app/outputs/flutter-apk/app-release.apk` |
| macOS | `flutter build macos --release` | `build/macos/Build/Products/Release/FerryBeam.app` (arm64 + x86_64) |
| iOS | `flutter build ios --release` | `build/ios/iphoneos/Runner.app` |
| Linux | `flutter build linux --release` | `build/linux/x64/release/bundle/` (the program `ferrybeam` with its `lib/` and `data/`) |

`--debug` builds work too, but cargokit only passes `--release` to Cargo for release and profile builds, so a
debug app also has a debug Rust core and moves data far more slowly. A first macOS release build takes about
15–20 minutes (two architectures); incremental builds take about a minute.

The Linux app builds only on Linux. On a Windows or Mac development machine, `app/tool/linux_docker.sh` runs
any command in an Ubuntu 22.04 image against a copy of the checkout (tracked files plus new files that are not
ignored), kept in a Docker volume so that later runs are incremental. Ubuntu 22.04 is the oldest system a
build has to run on; what is built there also runs on newer ones.

```sh
app/tool/linux_docker.sh 'cd app && flutter build linux --release'
app/tool/linux_docker.sh -o out 'cd app && flutter build linux --release'   # also writes out/ferrybeam-linux.tar.gz
app/tool/linux_docker.sh 'cd app && flutter test'
app/tool/linux_docker.sh 'bash app/tool/test_linux_native.sh'
# the three packages (.deb, .rpm, .tar.gz), into app/build/linux/packages inside the volume
app/tool/linux_docker.sh 'cd app && flutter build linux --release && cd .. && bash app/tool/package_linux.sh'
```

`package_linux.sh` takes the version from `app/pubspec.yaml` (`-v X.Y.Z` for another one; it must be the
version the bundle was built with) and writes to `app/build/linux/packages` (`-o DIR` for another folder).

`-w NAME` picks another volume (`fb-linux-NAME`), for two runs at the same time; each holds a full build
(several GB), so remove volumes that are no longer needed (`docker volume rm`). The image has no screen: a
program is started there with `xvfb-run -a dbus-run-session -- <command>`, without a tray host or a
notification server.

Builds that understand the debug launch options used by the automated tests are made with the compile-time
flag `FB_TEST_HOOKS`; see [testing.md](testing.md#test-hook-builds).

## Everyday commands

From the repository root:

```sh
# tests and lints for the four crates
cargo test   -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo clippy --all-targets -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo fmt --check

# Android cross-check of the core (needs the NDK and cargo-ndk)
cargo ndk -t arm64-v8a check -p ferrybeam-core

# CLI smoke test (python3 on macOS / Linux)
cargo build --release -p ferrybeam-cli
python crates/ferrybeam-cli/smoke/smoke.py
```

In `app/`:

```sh
flutter analyze
flutter test
cd rust && cargo test --lib        # bridge crate unit tests
```

What each of these covers, and the heavier end-to-end tools, are described in [testing.md](testing.md).

## Running a local server stack

`deploy/dev/docker-compose.yml` runs `ferrybeam-server` and the official `iroh-relay` image over plain HTTP
on loopback, for checking the server image and the relay's admission callback to the server. It is not
for production: the relay token is a public development value.

```sh
docker compose -f deploy/dev/docker-compose.yml up -d --build
curl http://127.0.0.1:8080/healthz              # server API
curl -i http://127.0.0.1:3340/generate_204      # relay (--dev mode)
docker compose -f deploy/dev/docker-compose.yml down -v
```

Without Docker, the server alone runs with
`cargo run -p ferrybeam-server -- --config deploy/dev/ferrybeam-server.toml` (database under the
git-ignored `deploy/secrets/`). A CLI instance can be pointed at it with
`ferrybeam set --server-url http://127.0.0.1:8080`. Configuration keys and production deployment are in
[deployment.md](../operations/deployment.md).

Development and test runs should not touch the official relay and server: set
`FERRYBEAM_NO_OFFICIAL_SERVICES=1` for every CLI process (an unset relay then means iroh's public relays, an
unset server means none). App builds with test hooks never use the official services.

## Conventions

- **Stay inside the module you are changing.** The UI only calls the core's `Node` facade and never touches
  the network or the database; the core is shared by every platform and the CLI; platform code lives in the
  platform folders under `app/`. Keep a change within one of these areas where possible, and when it must
  cross a boundary, change the contract document first (for example the core-to-native Bluetooth contract in
  [bluetooth.md](../architecture/bluetooth.md)).
- **Document interface changes.** A change to the wire format, the database layout or a public interface
  (the `Node` facade, the CLI's JSON output, the server API) is described in the commit message and in the
  matching reference document, and its dependants (app, CLI, server, iOS notification extension) are updated
  in the same change.
- **Existing users' data survives updates.** The app is released. A change must never make an installed user
  lose data, reinstall or pair again. Database layout, settings files and file locations change only by adding
  to them, or with a migration that runs by itself on the first start after the update; wire formats stay
  compatible with released versions. The core has no migration mechanism yet (it refuses to open a database
  whose layout does not match and says so), so the first change to the database layout has to bring one.
- **Do not write iroh code from memory.** iroh's API changed substantially across 1.x. Check the exact
  version's documentation on docs.rs or its source in `~/.cargo/registry` before using an API.
- **No debug entry points in user builds.** Test hooks and debug launch options exist only in builds made
  with `--dart-define=FB_TEST_HOOKS=true`; normal builds compile them out.
- **Keep the official server a lightweight intermediary.** Anything that would make the official relay or
  server carry file traffic or store files needs an explicit design decision first.
- **Parallel builds.** When several people or agents build at once, give each its own `CARGO_TARGET_DIR`
  (for example `target-<name>` in the repository root; `/target-*/` is git-ignored) so they do not wait on
  Cargo's lock. Each one takes 2–14 GB, so keep only two or three and delete them when the work is done; the
  same goes for end-to-end work directories.
- **Formatting and lints.** `cargo fmt` and `clippy --all-targets` must be clean; `flutter analyze` must
  report no issues. User-facing strings live in the `.arb` files (all languages are changed together); see
  [app.md](app.md) for the copy style.
