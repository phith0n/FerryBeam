# FerryBeam

**Send text, photos and files between your own devices — on the same Wi-Fi, across the internet, or over Bluetooth when there is no network at all.**

FerryBeam is for one person and their devices: your phone, your laptop, your desktop. Pair a new device once with a
code, then type or drop something in and it arrives on the device you chose. You never pick a network mode, a server
or a protocol: FerryBeam tries the fastest way to reach each device and falls back on its own. Everything is
end-to-end encrypted, and FerryBeam's servers never store your files.

<p align="center">
  <img src="docs/images/screenshot-macos-window.png" alt="FerryBeam on macOS" width="68%">
  &nbsp;
  <img src="docs/images/screenshot-ios-1.png" alt="FerryBeam on iPhone" width="22%">
</p>

## Features

- **Text, photos and files** to one device or to all of them at once, with per-device delivery status
  (waiting, sent, delivered).
- **One pairing code to add a device.** Scan the QR code, or paste the text code on a device without a camera.
- **Works anywhere your devices are.** Same Wi-Fi, different networks, or no network at all with Bluetooth Low Energy
  when the two devices are close together.
- **Interrupted transfers resume** from where they stopped, after a network change, a restart or a crash.
- **Text reaches devices that are offline.** It is held, encrypted, in a mailbox on the server and delivered when the
  device comes back; on iPhone a push notification shows it even when the app is closed.
- **Files stay inside FerryBeam** until you save them where you want them. Storage settings show the space used and
  clear old or already-saved files.
- **Delete from all devices** removes an item, and its file, from every device that received it.
- **Fits each platform.** Share sheet on Android and iOS, tray icon and "Start with Windows" on Windows, menu bar and
  "Open at login" on macOS, drag and drop and paste on desktops, system notifications everywhere.
- **No setup.** One good default for everything and no choices on first launch. Technical options (your own relay or
  server, local-network-only mode, slow-connection rules for files) live under *Advanced settings*.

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

- **Every device has a key pair; its public key is its device ID.** Devices dial each other by device ID over QUIC
  using [iroh](https://github.com/n0-computer/iroh), so the connection itself proves who is on the other end.
- **Pairing** exchanges one short-lived code (a QR code or a text code). The two devices then share a signed
  **roster** — the list of devices in your circle — and keep it in step whenever they meet. Removing a lost device is
  one signed entry in that roster: your other devices stop sending to it and stop accepting content from it.
- **Connection choice is automatic.** Devices on the same local network find each other and connect directly. Across
  networks, iroh punches a direct path through NATs when it can. When it can't, traffic goes through a **relay** that
  only forwards encrypted bytes and is rate-limited on the official service. With no network at all, two nearby
  devices connect over **Bluetooth LE**. Relay and Bluetooth are "slow links": large files ask before using them,
  direct connections are unlimited.
- **End-to-end encryption.** Live traffic is QUIC/TLS between the two devices' keys, whichever path it takes. Text for
  an offline device is sealed to that device's key (X25519 + ChaCha20-Poly1305) before it is put in the mailbox.
- **The server is a light intermediary.** The official service is two programs: an [`iroh-relay`](https://github.com/n0-computer/iroh)
  and `ferrybeam-server`, which registers devices, holds encrypted text in a small mailbox, sends push notifications
  and wake-ups, and admits devices to the relay. It never sees content and never stores files. Without it, FerryBeam
  still works on the local network and over Bluetooth.

The full design is in [docs/architecture/overview.md](docs/architecture/overview.md).

## What makes it different

- **Your devices only.** No contacts, no accounts, no sharing with strangers. Pairing is the only way in.
- **It keeps working when the network doesn't.** LAN, internet and Bluetooth are one product, not three modes.
- **Messages go only where you send them.** Each item is delivered point to point to the devices you chose, not
  broadcast to a shared log.
- **The server can't read, and doesn't hold, your files.** Files travel device to device; the mailbox only ever holds
  small encrypted text.
- **Self-hostable.** The relay and server are a Docker Compose file away, and the app can point at them under
  *Advanced settings*.

## Platforms

| Platform | Status | Notes |
|---|---|---|
| Windows | App | Tray icon, start with Windows, drag and drop, Bluetooth |
| Android | App | Share sheet, background transfers, Bluetooth |
| macOS | App | Menu bar, open at login, drag and drop, Bluetooth |
| iOS (iPhone) | App | Share extension, push notifications; Bluetooth while the app is open; no automatic local discovery |
| Linux | App | Tray icon, start at login, drag and drop, Bluetooth; `.deb`, `.rpm` and `.tar.gz` packages for x86-64 |
| Command line | `ferrybeam` | Windows, macOS, Linux; all features except Bluetooth |

The apps are built with Flutter on a shared Rust core; the command-line client uses the same core.

## Quick start

### Using FerryBeam

1. Install FerryBeam on two of your devices.
2. On both, open **Add device**. Scan the code shown on one device with the other (or copy the pairing code and paste
   it).
3. Done. Type a message or drop a file into the conversation with that device, or into **All Devices**.

To add a third device, pair it with any device you already have.

### Building from source

You need a Rust toolchain; the apps also need Flutter and the platform SDKs (Visual Studio, Android NDK, Xcode).
See [docs/development/getting-started.md](docs/development/getting-started.md) for the full setup.

```sh
# Rust crates: test and run the command-line client
cargo test -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo build --release -p ferrybeam-cli
./target/release/ferrybeam --help

# Apps (from app/)
cd app
flutter test
flutter build windows   # or: apk, macos, ios, linux — depending on your OS

# Local server + relay for development (needs Docker)
docker compose -f deploy/dev/docker-compose.yml up --build
```

## Repository layout

```
crates/ferrybeam-core     Core library: identity, roster, pairing, messages, file transfer, connections, Bluetooth, storage
crates/ferrybeam-cli      Command-line client `ferrybeam`
crates/ferrybeam-api      Server HTTP types, request signing, async client
crates/ferrybeam-server   Server: device registration, mailbox, push, wake, relay admission
app/                      Flutter app (Windows, Android, macOS, iOS, Linux); app/rust is the bridge to the core
deploy/                   Dockerfile and Docker Compose for the relay and server
```

## Documentation

Start at [docs/README.md](docs/README.md). Highlights:

- [Architecture overview](docs/architecture/overview.md)
- [Core API](docs/reference/core-api.md) and [CLI reference](docs/reference/cli.md)
- [Server API](docs/reference/server-api.md) and [deploying your own server](docs/operations/deployment.md)
- [Getting started as a developer](docs/development/getting-started.md)

## Project status

Version **1.0.0**, the first release. Planned work and known issues are in [TODO.md](TODO.md); user-facing
changes are in [CHANGELOG.md](CHANGELOG.md).

## License

FerryBeam is licensed under the [Apache License, Version 2.0](LICENSE). Some bundled third-party files keep
their own licenses, which are stated next to them.
