# FerryBeam documentation

This is the index of FerryBeam's documentation: how the system is designed, the interfaces of each component, how to
build and test it, and how to run the server. For what FerryBeam is and a quick start, see the
[project README](../README.md).

## Where to start

- **Users:** the [project README](../README.md) explains what FerryBeam does and how to add a device.
  [CHANGELOG.md](../CHANGELOG.md) lists what each release brings.
- **App developers:** [Getting started](development/getting-started.md) to set up a machine, then the
  [architecture overview](architecture/overview.md), [the app](development/app.md) and the
  [core API](reference/core-api.md) the app is built on. The web version: [web.md](development/web.md).
- **Protocol implementers:** the [architecture overview](architecture/overview.md), then [protocol](architecture/protocol.md),
  [security](architecture/security.md), [membership](architecture/membership.md) and the [server API](reference/server-api.md).
- **Operators running their own relay and server:** [deployment](operations/deployment.md) and the
  [server API](reference/server-api.md); [deploy/README.md](../deploy/README.md) is the short version next to the Compose files.

## Architecture

How FerryBeam works and why.

| Document | Contents |
|---|---|
| [overview.md](architecture/overview.md) | Components, how they fit together, product principles; start here |
| [connectivity.md](architecture/connectivity.md) | Choosing a path: local network, hole-punched direct, relay, Bluetooth; online status; a device in a browser |
| [security.md](architecture/security.md) | Device identity, encryption, threat model and its limits |
| [protocol.md](architecture/protocol.md) | Wire protocols between devices: connection setup, pairing, session handshake, mailbox envelopes |
| [membership.md](architecture/membership.md) | The device roster: records, merge rule, pairing, removing and leaving a device |
| [messaging.md](architecture/messaging.md) | Point-to-point messages, delivery status, retraction, the timeline |
| [file-transfer.md](architecture/file-transfer.md) | Uploads and downloads, resume, slow-link rules, in-app file storage |
| [bluetooth.md](architecture/bluetooth.md) | The Bluetooth LE transport and the contract between the core and each platform's native layer |
| [wifi-link.md](architecture/wifi-link.md) | The temporary Wi-Fi network for large files between nearby devices, and its contract with the native layers |

## Reference

Exact interfaces.

| Document | Contents |
|---|---|
| [core-api.md](reference/core-api.md) | The core library's `Node` API: methods, events, errors, configuration |
| [cli.md](reference/cli.md) | `ferrybeam` command-line client: commands, options, JSON output |
| [server-api.md](reference/server-api.md) | Server HTTP API: request signing, endpoints, limits, push, relay admission |

## Development

Building, testing and shipping.

| Document | Contents |
|---|---|
| [getting-started.md](development/getting-started.md) | Toolchains, building the crates and apps, running locally |
| [app.md](development/app.md) | Flutter app structure, platform integration, launch options, test hooks |
| [web.md](development/web.md) | The web version: page and worker, builds and the servers each talks to, hosting |
| [platform-notes.md](development/platform-notes.md) | Per-platform build pitfalls and constraints (Windows, Android, macOS, iOS, browser) |
| [testing.md](development/testing.md) | Unit and integration tests, smoke tests, web checks, end-to-end scripts, manual checklists |
| [releasing.md](development/releasing.md) | Versioning, signing, and publishing to each store |
| [app-store-listing.md](development/app-store-listing.md) | App Store Connect text, answers and screenshots, including the hero image |
| [google-play-listing.md](development/google-play-listing.md) | Play Console setup and app signing, store listing, Data safety and other declarations, the closed test |

## Operations

Running the official service or your own.

| Document | Contents |
|---|---|
| [deployment.md](operations/deployment.md) | Architecture of the relay, server and web deployment, configuration, upgrades, monitoring |
| [deploy/README.md](../deploy/README.md) | Quick start next to the Compose files; points to deployment.md |

## Project files

| File | Contents |
|---|---|
| [README.md](../README.md) | What FerryBeam is, features, quick start |
| [CHANGELOG.md](../CHANGELOG.md) | User-facing changes per release |
| [changelog/](changelog/) | Its translations, one file per language ([zh.md](changelog/zh.md), [zh-hant.md](changelog/zh-hant.md), [ja.md](changelog/ja.md)) |
| [TODO.md](../TODO.md) | Completed milestones, open work, known issues, ideas |
