# Architecture overview

This document describes FerryBeam as a whole: its components, how they fit together, the main data flows, what is
stored on each device, and where the code lives. It is the starting point for anyone who wants to understand or
change the system. Each section links to a more detailed document.

## What FerryBeam does

FerryBeam shares text and files between the devices of one person: phones, tablets, desktops and a command line
client. The set of a person's devices is called the **circle**; each device in it is a **member**, identified by its
**device ID** (its Ed25519 public key). Devices join a circle by **pairing**: one device shows a **pairing code**
(a ticket, as a QR code or as text) and the other one uses it.

Devices talk to each other directly whenever they can and pick the connection by themselves: the local network, a
hole-punched direct connection over the internet, a rate-limited **relay**, or Bluetooth LE when there is no network
at all. The user never chooses: the app is built for non-technical users, so every setting has one good default,
nothing is asked on first launch, and technical options live under "Advanced settings". Everything is end-to-end
encrypted; the official services only pass on ciphertext.

## Components

| Component | Where | Role |
|---|---|---|
| Core library `ferrybeam-core` | `crates/ferrybeam-core` | Everything except the user interface: device identity, the roster (membership), messages, file transfer, connection management, the server client, local storage. Its public entry point is the `Node` facade. |
| Command line client `ferrybeam` | `crates/ferrybeam-cli` | A full FerryBeam device for technical users and scripts, built on the same `Node`. `ferrybeam run` keeps a node online and serves one-shot commands from other terminals over a local, token-protected channel. See [cli.md](../reference/cli.md). |
| Flutter app | `app/` | The graphical app for Windows, Android, macOS and iOS. The Dart UI calls the core through a thin bridge. Platform code (Kotlin, Swift, C++) provides key storage, push notifications and the Bluetooth radio. See [app.md](../development/app.md). |
| Bridge `ferrybeam_bridge` | `app/rust` | flutter_rust_bridge glue between Dart and the core, plus the platform key protectors. Built separately from the Rust workspace. |
| Browser module `ferrybeam-web` | `crates/ferrybeam-web` | The core built as WebAssembly for a dedicated Web Worker: the worker's start-up (single-instance lock, storage), the key protector for a browser, and the node behind calls that take and return JSON. |
| Web page | `web/` | The page for browsers (Vite, TypeScript, Preact). Its backend posts each call to the worker that runs the browser module. See [web/README.md](../../web/README.md). |
| API crate `ferrybeam-api` | `crates/ferrybeam-api` | The contract between devices and the server: JSON types, error codes, limits, the `FB1` request signature, and an async client. It does not depend on iroh. |
| Server `ferrybeam-server` | `crates/ferrybeam-server` | A lightweight intermediary (axum + SQLite): device registration, the text **mailbox** for offline devices, **push / wake** notifications, and the admission callback for the relay. See [server-api.md](../reference/server-api.md). |
| Relay `iroh-relay` | `deploy/` | The official, unmodified iroh relay. Forwards encrypted QUIC packets between devices that cannot reach each other directly, at a limited rate. See [deployment.md](../operations/deployment.md). |

The core uses [iroh](https://iroh.computer) 1.7: every device is an iroh endpoint whose endpoint ID is the device ID,
and every connection is QUIC, authenticated by the device keys of both ends. iroh handles hole punching and relay
fallback; FerryBeam adds three application protocols on top (pairing, sync, transfer).

```mermaid
flowchart TB
  subgraph Device["One device"]
    UI["Flutter UI (Dart)"] --> Bridge["app/rust bridge"]
    CLI["ferrybeam CLI"]
    Bridge --> Node
    CLI --> Node
    subgraph Core["ferrybeam-core"]
      Node["Node facade"] --> Logic["roster · messages · transfers · server client"]
      Logic --> Store[("SQLite + files/")]
      Logic --> Iroh["iroh endpoint (QUIC)"]
    end
    Native["Platform code: keychain / Keystore / DPAPI, push, Bluetooth"] -.-> Bridge
  end
  Iroh <-->|"LAN / hole-punched direct"| Peer["Other member"]
  Iroh <-->|"encrypted packets"| Relay["iroh-relay"]
  Relay <--> Peer
  Iroh <-.->|"Bluetooth LE"| Peer
  Logic -->|"signed HTTPS"| Server["ferrybeam-server"]
  Relay -->|"admission callback"| Server
  Server -->|"FCM / APNs"| Peer
```

### How the parts fit together

- **The UI only calls `Node`.** The app and the CLI start one node per data directory, call its methods and listen to
  its events. They never touch the network or the database. The methods and events are documented in
  [core-api.md](../reference/core-api.md).
- **One core for every platform.** The same Rust library runs on Windows, Android, macOS, iOS, in the CLI and, built
  as WebAssembly, in a browser. Platform differences are limited to three seams the host supplies (a `KeyProtector`
  for the identity key, a push token, and, in the app, a Bluetooth driver) and to the core's own platform layer,
  described below.
- **The official services are optional.** Devices on the same network find each other by mDNS and work without any
  server (the iPhone app has no mDNS and relies on addresses it already knows; see
  [platform-notes.md](../development/platform-notes.md)). The relay and server add reachability across networks and delivery to devices that are asleep. Under the
  "LAN only" setting no server is ever contacted.
- **The official server is a lightweight intermediary.** The relay forwards ciphertext at a limited speed; the
  mailbox holds only small encrypted envelopes (text and membership updates), never files. File bytes always travel
  between the devices themselves.

### The platform layer

The core's logic is one code base. Whatever it needs from the system it runs on, it asks of one module, the
**platform layer** (`crates/ferrybeam-core/src/sys/`); no other module of the core calls the system's clocks, the
async runtime or the file system directly, and a lint configuration (`clippy.toml` in the crate) refuses such calls
outside it. The layer has two implementations, chosen by the build target:

- `sys/native`, for desktop and phone systems: a thin wrapper around Tokio and the standard library.
- `sys/web`, for a browser (`wasm32-unknown-unknown`): the core runs in a dedicated Web Worker, on that worker's one
  thread, on the browser's timers, promises and origin private file system (OPFS).

| Part | What the core asks of it | In a browser |
|---|---|---|
| `sys::time` | The monotonic clock and the wall clock, `sleep` and `timeout`. | `performance.now`, `Date.now`, `setTimeout`. |
| `sys::task` | A `Spawner` that starts the node's background tasks (the node keeps one, so its synchronous methods can start tasks from any thread), and **blocking sections**: work that must not hold up the other tasks. | Tasks are promises on the worker's event loop. There is no thread to block: see below. |
| `sys::fs` | Files and directories. | A table in memory over the real OPFS tree: see below. |
| `sys::db` | Opening the SQLite database. | SQLite keeps it in a store of its own in OPFS (a pool of files that are already open, which lets SQLite stay synchronous), next to the files of `sys::fs`. |
| `sys::disk`, `sys::quarantine`, `sys::logfile` | The free space of a volume, the operating system's mark on received files, the log file of the host. | The space the browser grants the origin (`navigator.storage.estimate()`); no marks; no log file. |

The interface is kept to what both can provide:

- **Tasks.** Everything is started through the `Spawner`; only starting a node asks for a runtime. The futures of the
  core are `Send` on every target: in the browser the JavaScript values inside them are wrapped, and never leave the
  worker's thread.
- **Blocking sections** come in two forms. A short one (checking signatures, a database transaction) is a closure.
  A long one that reads or writes files (hashing the files of a send, moving files in, export) is a future that
  blocks only between two kinds of points it awaits: opening a file, and a "breathe" point after each piece of work.
  `sys/native` runs both forms on Tokio's blocking threads, where those points complete at once. `sys/web` runs them
  as ordinary tasks; a breathe point gives the event loop its turn when the tasks have kept the thread for about 12 ms.
- **Files.** Calls about names, metadata and directories, and reading or writing a whole small file (the identity
  key), are synchronous. Opening a file to read or write its bytes is always awaited: by async tasks (transfers),
  which also await every read and write, and inside blocking sections, where reads and writes are then plain blocking
  calls. `settle` waits until every change made so far has reached the file system; the core awaits it before its
  database records that a file is in place (a new identity key, a finished download).

#### Files in a browser

OPFS answers nothing at once (every call on a directory is a promise), and only a file's *synchronous access handle*,
which exists in dedicated workers only, reads and writes without waiting. `sys/web` therefore keeps the names itself:

- When the worker starts, before a node does, the host mounts one OPFS directory: its whole tree is read once into a
  **table** (every folder and file with its size and modification time). From then on names, metadata and folders
  are answered from the table.
- A change (create, rename, remove, writing a small file) updates the table at once and is put on a **queue** that a
  background task applies to the real tree, in order. The real tree has the same names and folders as the table, so
  the host can give the user a file as the browser's own `File` object.
- **Opening** a file waits until the queue has applied what was queued before, then takes the file's access handle.
  A file has one access handle; everybody who has the file open shares it, each with a position of their own.
  Reads and writes complete at once, and give the event loop its turn like breathe points do, so a loop over them
  cannot freeze the worker.
- A queued rename or removal of a file that is still open waits (at most five seconds) until it is closed: the
  browser refuses to rename or remove a file with an access handle.
- If the worker ends with changes still queued, they did not happen: the next start reads the tree as it is. Because
  of `settle`, the database never names a file that is not there under that name; what it does not know of (a file
  whose removal was lost, a finished download not yet recorded) is treated as on any platform: orphans are removed
  after their grace period, the download finds its partial file missing and starts again.
- Nobody else can write these files, and the browser's modification times have millisecond precision and are not
  guaranteed to survive a rename. So "is this still the file the database recorded?" compares the size only in a
  browser (`sys::fs::change_stamp` is constant there; on other systems it is the modification time in nanoseconds).
  Modification times are used only for "has not changed for a while" (stale partial downloads, orphans).

The browser gives the endpoint no sockets: a node there reaches other devices through its relay only, without mDNS,
port mapping or Bluetooth, and its host holds a Web Lock so that the same device never runs in two tabs.

#### The device's key in a browser

A browser has no keychain a page can use. The identity key is sealed like on Android and macOS (ChaCha20-Poly1305
under a 32 byte key-encryption key, format `FBS1`), and the key-encryption key is kept in IndexedDB encrypted by an
AES-GCM `CryptoKey` that the browser generated as non-extractable: script can use that key but never read it. Without
the key-encryption key the node does not start; an identity that does not open is never replaced by a new one. What
this does and does not protect against is in [security.md](security.md#device-keys-and-their-storage).

Giving a device up ("reset this device") removes everything of it. The worker that runs the device has its
files open, so it only writes a mark; the page ends it, and the next worker removes the key, the files and the
database before it opens anything. A removal that is interrupted is finished by the next start.

## Main data flows

### Pairing

1. Device A creates a pairing ticket: its device ID, its relay URL, its direct addresses and a one-time 16-byte secret.
   The app shows it as a QR code (valid 60 s, replaced every 30 s) or as text (valid 10 min).
2. Device B uses the ticket: it dials A's device ID (relay first, direct addresses after a head start, Bluetooth at the
   same time) and presents the secret, followed by its roster.
3. A checks the secret. For a text code that would add B to an existing circle, A's user confirms first; a QR code is
   never confirmed, since it had to be scanned from A's screen.
4. The two devices exchange rosters, each writes a signed "the other device is present" record, and both are members.
   The new membership then spreads to the other members on their next connection or through the mailbox.

Details: [membership.md](membership.md) for the rules, [protocol.md](protocol.md#pairing-ferrybeampair6) for the wire
exchange.

### Sending text

1. The sender's `Node` creates a **message**: the text, signed by the author, naming its recipient devices.
2. For every recipient with a live session, the message goes over the sync connection and the recipient answers with
   an acknowledgement after storing it.
3. A recipient that is offline gets the message in a sealed envelope in its server mailbox. The server pushes a `mail`
   notification to devices with a push token, which in the apps means iPhones (with the envelope inside when it is
   small). While running, every device also reads its mailbox about once a minute, which is how devices without push
   (desktops, Android, the CLI) receive it.
4. Messages never pass through other members: they go only from the author to each recipient.

Details: [messaging.md](messaging.md).

### Sending a file

1. The sender hashes the file (BLAKE3) and sends a file entry message (name, size, MIME type, hash) to the recipients,
   exactly like a text.
2. Each recipient pulls the bytes over a separate transfer connection, from the author or from another recipient that
   already holds a verified copy. Files download automatically (on phones up to a size limit the user can change);
   partial downloads resume where they stopped.
3. The finished file is checked against the hash the author signed, then kept inside FerryBeam's own storage until the
   user exports it.
4. On a **slow link** (relay or Bluetooth) large files wait for a direct connection or for the user's consent; a direct
   connection is never limited. See [connectivity.md](connectivity.md#slow-links-and-file-rules).

Details: [file-transfer.md](file-transfer.md).

### Offline delivery and wake

```mermaid
sequenceDiagram
  participant A as Sender
  participant S as ferrybeam-server
  participant P as FCM / APNs
  participant B as Recipient (asleep)
  A->>S: POST /v1/mailbox/B (sealed envelope)
  S->>P: push {t: mail, from: A, p: envelope?}
  P->>B: notification
  B->>B: open envelope, store message
  B->>S: GET /v1/mailbox, ack
  Note over A,B: When B wants a file from an offline A
  B->>S: POST /v1/wake/A
  S->>P: push {t: wake, from: B}
  P->>A: notification, A comes online and B connects
```

The mailbox carries only what fits in an envelope (16 KiB by default): texts, file entries, retractions and roster
updates. Text too large for an envelope waits for a direct connection, and its recipient is woken instead. File bytes
never go through the server. A message delivered through the mailbox shows as sent until the two devices connect
directly and the recipient confirms it.

## Local storage

Everything a device keeps lives in its data directory:

| Path | Content |
|---|---|
| `identity.key` | The device's Ed25519 secret key, wrapped by the platform's `KeyProtector` (see [security.md](security.md#device-keys-and-their-storage)). |
| `ferrybeam.db` | SQLite database: roster records and profiles, messages and their deliveries, file state and progress, remembered peer addresses, settings, the mailbox outbox. |
| `files/received/<author>-<stamp>/` | Received files, one folder per file message (partial downloads end in `.fbpart`). |
| `files/sent/<random>/` | Files handed over for sending where the app cannot keep a path to the original (phones, the browser) or there is none (a picture pasted from the clipboard on a computer). |
| `logs/` | The diagnostics log the host writes, with public IP addresses masked. |

File paths in the database are stored relative to the data directory, so the directory can move between starts (as it
does on iOS updates). Received files stay inside FerryBeam until the user exports them; the core also applies cleanup
rules and storage warnings. See [file-transfer.md](file-transfer.md).

## Repository layout

```
crates/ferrybeam-core     core library (Node facade, roster, messages, transfers, networking, storage);
                          src/sys is its platform layer
crates/ferrybeam-web      the core as a WebAssembly module for a browser worker; build.sh
web/                      the web page (Vite + TypeScript + Preact) and the page's side of its backend
crates/ferrybeam-cli      command line client `ferrybeam`; smoke/ holds the end-to-end smoke script
crates/ferrybeam-api      server API types, request signing, async client (no iroh dependency)
crates/ferrybeam-server   server: registration, mailbox, push, relay admission (axum + SQLite)
app/                      Flutter app (lib/ Dart, android/ ios/ macos/ windows/ platform code)
app/rust                  flutter_rust_bridge bridge crate (outside the Cargo workspace)
deploy/                   Dockerfile and docker-compose for iroh-relay + ferrybeam-server + edge proxy
scripts/                  environment scripts for the development machines
docs/                     this documentation
```

## Further reading

- [connectivity.md](connectivity.md): how devices find and reach each other.
- [security.md](security.md): threat model and guarantees.
- [protocol.md](protocol.md): wire formats.
- [membership.md](membership.md), [messaging.md](messaging.md), [file-transfer.md](file-transfer.md),
  [bluetooth.md](bluetooth.md): the subsystems in depth.
- [core-api.md](../reference/core-api.md), [server-api.md](../reference/server-api.md): the interfaces.
