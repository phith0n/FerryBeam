<p align="center">
  <img src="web/public/favicon.svg" alt="FerryBeam logo" width="96" height="96">
</p>

<h1 align="center">FerryBeam</h1>

<p align="center"><strong>Your devices. Near or far.</strong></p>

<p align="center">
  Send text, photos and files between your own phones and computers.<br>
  Pair once, and FerryBeam connects them by itself over Wi-Fi, the internet or Bluetooth.
</p>

<p align="center">
  <a href="https://ferrybeam.com">Website</a> ·
  <a href="https://ferrybeam.com/download/">Download</a> ·
  <a href="https://web.ferrybeam.com">Web app</a> ·
  <a href="https://ferrybeam.com/security/">Security</a> ·
  <a href="docs/README.md">Docs</a>
</p>

<p align="center">
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/phith0n/FerryBeam"></a>
  <img alt="Platforms: iOS, Android, macOS, Windows, Linux, Web" src="https://img.shields.io/badge/platforms-iOS%20%7C%20Android%20%7C%20macOS%20%7C%20Windows%20%7C%20Linux%20%7C%20Web-informational">
</p>

<p align="center">
  <img src="docs/images/screenshot-macos-window.png" alt="FerryBeam on macOS" width="68%">
  &nbsp;
  <img src="docs/images/screenshot-ios-1.png" alt="FerryBeam on iPhone" width="22%">
</p>

## Why FerryBeam

- **Text, photos and files, in one place.** Paste a link or a note, share photos from other apps, drag in files.
  Each device has one conversation with everything you sent it, like a chat with yourself. Send to one device or to
  all of them, and see when each one has received it.
- **Any network, or none at all.** Same Wi-Fi, across the internet, or Bluetooth LE when there is no network. FerryBeam
  picks the path for each device and switches as things change. If the network goes away mid-transfer, two nearby
  devices carry on over Bluetooth from where they stopped.
- **Nothing to set up.** No account, no sign-up, no IP addresses, no connection modes. Scan a QR code once to pair a
  device. Every setting has one good default.
- **End-to-end encrypted. No files on servers.** Files travel from device to device. FerryBeam's servers only pass on
  ciphertext and never store a file.
- **Reaches devices that are offline.** A text for an offline device waits, encrypted, and arrives when the
  device comes back. On iPhone a notification shows it even when the app is closed.
- **On every device you own.** Apps for iPhone, Android, Mac, Windows and Linux, a web app for computers where you
  can't install anything, and a command-line client for scripts and servers.
- **Works without us.** On a local network FerryBeam needs no server at all. To reach across networks with your own
  infrastructure, the server in this repository and the stock iroh relay run from one Docker Compose file.
- **One Rust core.** Every app, the CLI and the web app (as WebAssembly) run the same library, built on
  [iroh](https://iroh.computer)'s QUIC.

Also: interrupted transfers resume after a network change, a restart or a crash; delete an item from every device at once; received files stay inside FerryBeam
until you save them. On each platform FerryBeam fits in: share sheet on phones, tray or menu bar icon and start at
login on computers, drag and drop, paste, and system notifications.

## Download

Current version: **1.3.1**.

| Platform | Download | Notes |
|---|---|---|
| iPhone | [App Store](https://apps.apple.com/app/id6838398416) | iOS 15 or later |
| Android | [FerryBeam.apk](https://dl.ferrybeam.com/android/FerryBeam.apk) | Android 7.0 or later; Bluetooth needs Android 12. Not on Google Play yet |
| Mac | [FerryBeam.dmg](https://dl.ferrybeam.com/macos/FerryBeam.dmg) | macOS 12 or later, Apple silicon and Intel |
| Windows | [Installer](https://dl.ferrybeam.com/windows/FerryBeam-Setup.exe) · [Portable .zip](https://dl.ferrybeam.com/windows/FerryBeam-portable.zip) | Windows 10 or later |
| Linux | [.deb](https://dl.ferrybeam.com/linux/FerryBeam.deb) · [.rpm](https://dl.ferrybeam.com/linux/FerryBeam.rpm) · [.tar.gz](https://dl.ferrybeam.com/linux/FerryBeam-linux-x64.tar.gz) | x86-64 |
| Web | [web.ferrybeam.com](https://web.ferrybeam.com) | A recent browser; nothing to install |
| Command line | [macOS](https://dl.ferrybeam.com/cli/ferrybeam-macos-universal.tar.gz) · [Windows](https://dl.ferrybeam.com/cli/ferrybeam-windows-x64.zip) · [Linux x86-64](https://dl.ferrybeam.com/cli/ferrybeam-linux-x64.tar.gz) · [Linux ARM64](https://dl.ferrybeam.com/cli/ferrybeam-linux-arm64.tar.gz) | One binary; or [build it from source](#building-from-source) |

The apps tell you when a new version is out. On Windows (installer) and Mac, one click installs it; on Android the
app downloads it and your phone asks to install it; the iPhone app updates through the App Store. Everything is also
on the [downloads page](https://ferrybeam.com/download/), and what changed in each version is in the
[changelog](https://ferrybeam.com/changelog/).

## Quick start

### Pair two devices

1. Install FerryBeam on two of your devices.
2. On both, open **Add device**. Scan the code shown on one device with the other, or copy the pairing code and paste
   it on a device without a camera.
3. Done. Pick the device, type a message or drop in a file, and press Send. **All Devices** sends to every device at
   once.

To add a third device, pair it with any device you already have. To use a computer where you can't install anything,
open [web.ferrybeam.com](https://web.ferrybeam.com) and scan its code with your phone.

### Command line

```sh
ferrybeam init --name "Build server"
ferrybeam pair <pairing code>             # copied from Add device in the app
ferrybeam text "Build passed"             # to all your devices
ferrybeam send build.log --to "My phone"  # to one device, by name or ID
ferrybeam --json devices                  # stable JSON for scripts
ferrybeam run                             # stay online and print what arrives
```

Every command and its JSON output: [docs/reference/cli.md](docs/reference/cli.md).

## How it works

```mermaid
flowchart LR
    A[Your phone] <-->|"1. same network (direct)"| B[Your laptop]
    A <-.->|"2. hole-punched direct connection"| B
    A <-.->|"3. relay (forwards ciphertext, rate-limited)"| R((Relay))
    R <-.-> B
    A <-.->|"4. Bluetooth LE, no network needed"| B
    A -.->|"offline text: encrypted envelope"| S[(Server mailbox)]
    S -.->|"push / wake"| B
```

- **A device's public key is its ID.** Devices dial each other by key over QUIC with
  [iroh](https://iroh.computer), so the connection itself proves who is on the other end.
- **Pairing** uses a one-time code (a QR code valid for 60 seconds, or a text code valid for 10 minutes). Paired
  devices share a signed **roster**, the list of your devices. Removing a lost device is one signed entry in it.
- **The path is chosen automatically:** the local network first, then a hole-punched connection across the internet,
  then a relay that only forwards encrypted packets, then Bluetooth LE. Between the local network, the hole-punched
  path and the relay, a connection switches without being interrupted; when it falls back to Bluetooth, transfers
  pick up where they stopped. On the relay and Bluetooth, files above 10 MiB ask before they go; the free official relay is
  speed-limited and takes files up to 100 MiB. Direct connections are never limited.
- **Offline text** is sealed to the recipient's key and left in the server's mailbox. Files never go through the server.

| What | How |
|---|---|
| Device identity | Ed25519 key pair made on the device; the public key is the device ID, and both ends of every connection check it |
| Live traffic | QUIC with TLS 1.3 between the two devices, on every path. Over Bluetooth the same QUIC connection runs inside an extra link encryption (X25519, ChaCha20-Poly1305) |
| Files | BLAKE3 hash signed by the sender; the receiver checks the file against it before it appears |
| Offline text | Sealed to the recipient's key with X25519 and ChaCha20-Poly1305; the server deletes it on delivery or after seven days |
| Keys at rest | Protected by the system: DPAPI on Windows, the Keystore on Android, the Keychain on macOS and iOS; on Linux and in the CLI, a file only the owner can read |

A relay can see device IDs, IP addresses, timing and traffic volume. It can't read your messages or file names.
Threat model and details: [docs/architecture/security.md](docs/architecture/security.md) and the
[security page](https://ferrybeam.com/security/). The full design starts at
[docs/architecture/overview.md](docs/architecture/overview.md).

## Platforms

| Platform | Status | Notes |
|---|---|---|
| Windows | App | Tray icon, start with Windows, drag and drop, Bluetooth |
| Android | App | Share sheet, background transfers, Bluetooth |
| macOS | App | Menu bar, open at login, drag and drop, Bluetooth |
| iOS (iPhone) | App | Share extension, push notifications; Bluetooth while the app is open; no automatic local discovery |
| Linux | App | Tray icon, start at login, drag and drop, Bluetooth; `.deb`, `.rpm` and `.tar.gz` packages for x86-64 |
| Web | [web.ferrybeam.com](https://web.ferrybeam.com) | Connects through the relay only, so files up to 100 MiB; online while its tab is open; no Bluetooth or notifications |
| Command line | `ferrybeam` | Windows, macOS, Linux; all features except Bluetooth |

The apps are built with Flutter on the shared Rust core; the command-line client and the web app use the same core.

## Self-hosting

The official service is two programs: an [`iroh-relay`](https://github.com/n0-computer/iroh) and `ferrybeam-server`,
which registers devices, keeps the encrypted text mailbox, sends push notifications and admits devices to the relay.
Run your own with the Docker Compose stack in [`deploy/`](deploy/) on a Linux host with two DNS names; see
[docs/operations/deployment.md](docs/operations/deployment.md). Then point each app at it under *Advanced settings*,
or the CLI with `ferrybeam set --relay … --server-url …`. Your own relay has no file-size cap, and you choose its
speed limit.

## Building from source

You need a Rust toolchain; the apps also need Flutter and the platform SDKs (Visual Studio, Android NDK, Xcode), and
the web app Node 20 or later. See [docs/development/getting-started.md](docs/development/getting-started.md) for the
full setup.

```sh
# Rust crates: test and run the command-line client
cargo test -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo build --release -p ferrybeam-cli
./target/release/ferrybeam --help

# Apps
cd app
flutter test
flutter build windows   # or: apk, macos, ios, linux, depending on your OS

# Web app
cd ../web
npm ci
npm run dev                            # the page with a simulated backend
npm run build:core && npm run build    # the real thing; needs the WebAssembly toolchain

# Local server + relay for development (needs Docker)
cd ..
docker compose -f deploy/dev/docker-compose.yml up --build
```

## Repository layout

```
crates/ferrybeam-core     Core library: identity, roster, pairing, messages, file transfer, connections, Bluetooth, storage
crates/ferrybeam-cli      Command-line client `ferrybeam`
crates/ferrybeam-api      Server HTTP types, request signing, async client
crates/ferrybeam-server   Server: device registration, mailbox, push, wake, relay admission
crates/ferrybeam-web      The core as WebAssembly for the web app's worker
web/                      Web app (Vite, TypeScript, Preact)
app/                      Flutter app (iOS, Android, macOS, Windows, Linux); app/rust is the bridge to the core
deploy/                   Dockerfile and Docker Compose for the relay and server
docs/                     Architecture, reference and development documentation
```

## Documentation

Start at [docs/README.md](docs/README.md). Highlights:

- [Architecture overview](docs/architecture/overview.md) and [security](docs/architecture/security.md)
- [Core API](docs/reference/core-api.md) and [CLI reference](docs/reference/cli.md)
- [Server API](docs/reference/server-api.md) and [deploying your own server](docs/operations/deployment.md)
- [Getting started as a developer](docs/development/getting-started.md)

## Contributing

Issues and pull requests are welcome. For a larger change, please open an issue first so we can agree on the approach
before you write the code. Write commit messages and pull requests in English. The conventions every change follows
are in [docs/development/getting-started.md](docs/development/getting-started.md#conventions).

## Project status

Version **1.3.1**. What changed in each release is in [CHANGELOG.md](CHANGELOG.md); planned work and known issues are
in [TODO.md](TODO.md).

## License

FerryBeam is licensed under the [Apache License, Version 2.0](LICENSE). Some bundled third-party files keep
their own licenses, which are stated next to them.
