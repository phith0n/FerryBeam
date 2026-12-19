# Bluetooth LE transport

This document describes how FerryBeam carries its connections over Bluetooth Low Energy (BLE) when two devices
are close to each other but have no network in common: the goals, the split between the Rust core and the
native code on each platform, the protocol on the air, how a link is tied to a device, flow control, and the
contract between the core, the Flutter bridge and the native layers. It is written for developers who change
any of those parts. **This document is the contract: change it first, then the code on every side.**

Terms used here: a *device* is one installation of FerryBeam, identified by its *device ID* (its Ed25519 public
key). A *link* is one GATT connection between two devices. The *central* (GATT client) is the side that found the
other by scanning and connected; the *peripheral* (GATT server) is the side that advertised. A *slow link* is a
connection that runs over the relay or over Bluetooth.

## 1. Goals and scope

- Two devices with no Wi-Fi, no mobile data and no shared LAN can still pair, exchange text and send files.
- All app platforms take part: Android, Windows, iOS and macOS. The command-line client does not use Bluetooth.
- Only BLE GATT is used: it is the one mechanism that all four platforms offer in both roles (central and
  peripheral). Classic Bluetooth is closed on iOS; Windows has no API for L2CAP channels.
- No pairing in the system's Bluetooth settings. Bluetooth only carries packets; FerryBeam runs its own
  encrypted connection over it.
- Bluetooth is the last resort. Path preference is: direct connection (LAN or hole-punched) > relay > Bluetooth.
- Expected throughput is tens of KB/s up to roughly 100–200 KB/s depending on the pair of devices. Text,
  photos and documents work well; large files work but slowly.
- Bluetooth is a slow link: it has its own connection state (`ConnState::Bluetooth`, shown to the user as
  "Connected, slower") and the slow-link file rules apply (files above a threshold wait for a faster
  connection unless the user chooses "Send now (slower)"). Unlike the shared relay there is no hard size cap,
  because Bluetooth costs the service nothing. The rules live in [file-transfer.md](file-transfer.md).

Platform requirements:

| Platform | Requirement |
|---|---|
| Android | Android 12 (API 31) or later. Older versions need location permission to scan; FerryBeam reports `unsupported` there. |
| iOS | Bluetooth works only while FerryBeam is in the foreground. The app declares no Bluetooth background mode (`UIBackgroundModes` lists only `remote-notification`), so iOS stops advertising and scanning when the app is suspended. |
| macOS | No extra requirement besides the Bluetooth permission. |
| Windows | An adapter that supports both LE roles. Windows has no Bluetooth permission for desktop programs. |

## 2. Structure

```mermaid
flowchart TB
    UI["UI (Dart)<br/>asks for the permission once"]
    Bridge["Bridge<br/>app/rust/src/ble.rs, api/node.rs<br/>app/lib/platform/ble_bridge.dart"]
    Core["Core: crates/ferrybeam-core/src<br/>ble.rs (contract types)<br/>ble_link.rs (chunks, handshake)<br/>ble_mgr.rs (links, on/off policy, iroh transport)"]
    Native["Native layer<br/>BleLink.kt / ble_link.cpp / BleLink.swift<br/>advertise, scan, connect, move chunks"]
    UI --> Bridge
    Bridge <--> Core
    Bridge <-- "MethodChannel app.ferrybeam/ble" --> Native
```

The native layer is deliberately dumb. Each platform implements only advertising, scanning, connecting and
moving opaque chunks. It does not know who is on the other end and never looks inside a chunk. Everything else
is written once in the core and tested without hardware: recognizing the device behind a link, cutting packets
into chunks and reassembling them, encryption, flow control, when to run Bluetooth at all, and path selection.

Inside the core, Bluetooth is an iroh *custom transport* (iroh feature `unstable-custom-transports`). It only
carries QUIC datagrams. Pairing, presence, messages and file transfer run over the same QUIC connection as on
any other network path; nothing above the transport knows about Bluetooth. The custom-transport API is outside
iroh's compatibility promise, so `iroh` is pinned to an exact version (`=1.4.1`) in
`crates/ferrybeam-core/Cargo.toml` and `app/rust/Cargo.toml`, together with the crates whose types the transport
needs and iroh does not re-export (`iroh-base`, `noq-udp`, `n0-watcher`).

## 3. Air protocol

### 3.1 GATT service

| Item | UUID |
|---|---|
| Service | `1271f6b1-9285-47cf-ad1e-f5071bd2fa4b` |
| RX characteristic (central writes, write without response) | `d78143b4-326f-4bda-abe9-0c05a408d080` |
| TX characteristic (peripheral notifies) | `71c1dcb9-ae6e-4734-bc2a-9b78960bdea9` |

The UUIDs are constants in `ble.rs` and are mirrored in every native file.

Advertising is connectable and carries only the service UUID: no name, no device identifier. Every FerryBeam
device advertises exactly the same data, and the operating systems rotate the Bluetooth address, so a device
cannot be tracked through its advertisements. The cost is that a device learns whether the other side is one of
its own only after connecting (section 4).

Every device runs both roles at once. A link in either direction is enough; when two devices connect in both
directions, the core keeps one link (section 5.2).

### 3.2 Chunks and messages

A link is an ordered channel of chunks. A chunk is at most `max_chunk` bytes: the negotiated ATT MTU minus 3,
capped by the core at 509 (`BLE_MAX_CHUNK`). A link that reports less than 20 (`BLE_MIN_CHUNK`) is refused.

What travels on a link are *messages*. A message is cut into one first chunk and any number of continuation
chunks; messages are never interleaved.

| Chunk | Layout |
|---|---|
| First | `[type: 1 byte][total length: 2 bytes, big-endian][start of content]` |
| Continuation | `[0x02][next part of content]` |

There are two message types on the air:

| Type | Message | Content |
|---|---|---|
| `0x10` | `HELLO` (plaintext) | `[version = 2][32-byte ephemeral X25519 public key][sender's max_chunk, 2 bytes big-endian]` (35 bytes) |
| `0x20` | `SEALED` | `[counter: 8 bytes, big-endian][ChaCha20-Poly1305 ciphertext ‖ 16-byte tag]` |

The plaintext of a `SEALED` message is `[inner type: 1 byte][content]`:

| Inner type | Message | Content |
|---|---|---|
| `0x01` | QUIC packet | the datagram as is |
| `0x11` | `AUTH` | a list of 16-byte tags (section 4) |
| `0x12` | `INTRO` | the sender's 32-byte device ID |

Each sealed message costs 28 bytes on top of its content: 3 (first-chunk header) + 8 (counter) + 1 (inner
type) + 16 (tag).

**Chunk size.** The ATT MTU is one value per connection, but not every platform reports it to the app (Android
as a peripheral reports 20 while the other side of the same connection sees 509). So each side puts its own
reported `max_chunk` into `HELLO`, and the link uses the larger of the two values, capped at 509. `HELLO` itself
is cut with the locally reported value; messages started after the peer's `HELLO` arrives use the new value. A
peer that overstates its value only breaks its own link: messages get truncated, the handshake fails and the
link is closed.

**Encryption.** Nonce = 4 zero bytes ‖ counter; associated data = the handshake transcript hash `th`
(section 4). Each direction has its own key and its own counter, starting at 0 and increasing by one per
message. A receiver accepts only counters larger than any it has seen (links lose messages, so the counter is
explicit). A counter is assigned when the first chunk of a message goes out, so counter order is send order and
control messages can still be put ahead of queued packets that have not started.

**Reassembly.** A first chunk discards any unfinished message and starts a new one. A continuation chunk
appends to the current message; if that exceeds the announced length, the message is dropped. A continuation
with no current message is dropped. A chunk of any other type is ignored and drops the unfinished message.
`SEALED` messages that fail to decrypt or do not increase the counter are dropped. Lost QUIC packets are
retransmitted by QUIC. A `HELLO` with a version other than 2 is ignored, so such a link is never recognized and
is closed after the recognition timeout; there is no version negotiation.

## 4. Recognizing the device behind a link

Once a link is up, both sides set up an encrypted channel and then prove inside it who they are. Only then is
the link assigned to a device. All of this is in `ble_link.rs` and uses only primitives the core already
depends on: X25519 (`curve25519-dalek`), the device's Ed25519 key converted to X25519 (as for mailbox
envelopes), BLAKE3 `derive_key` as KDF and `keyed_hash` as MAC, and ChaCha20-Poly1305. Every purpose has its own
derivation context string (`"ferrybeam ble link v2 ..."`).

1. **HELLO.** Each side sends `HELLO{2, ephemeral public key, max_chunk}` with a fresh ephemeral key per link.
   If the peer's ephemeral key equals any ephemeral key this device used on its last 64 links (including the
   current one), someone is reflecting this device's messages between links, and the link is closed at once with
   a ban.
2. **Keys.** `shared = X25519(own ephemeral secret, peer ephemeral public)`; an all-zero result (a low-order
   point) voids the link. `th = derive_key("…transcript", central ephemeral ‖ peripheral ephemeral)`. The
   central-to-peripheral key is `derive_key("…key central-to-peripheral", shared ‖ th)`; the other direction uses
   its own context. Everything after this is `SEALED`.
3. **AUTH.** Sent after receiving the peer's `HELLO`. It contains 16-byte tags (the first 16 bytes of a BLAKE3
   keyed hash):
   - For each *candidate* device c: `keyed_hash(K(me, c), "auth" ‖ th ‖ my role ‖ my device ID)`, where
     `K(me, c) = derive_key("…static pair key", X25519(my device secret, c's device public) ‖ both device IDs in
     byte order)`. Only these two devices can compute `K`. The sender's ID is included because both devices of a
     pair share `K`; without it, a device's own tag replayed elsewhere would pass as the peer's.
   - A pairing host adds, for each of its live pairing tickets,
     `keyed_hash(K_ticket, "ticket from host" ‖ th ‖ my role)`; a joining device adds, for the ticket it is
     using, `keyed_hash(K_ticket, "ticket from joiner" ‖ th ‖ my role)`, with
     `K_ticket = derive_key("…pairing ticket key", ticket secret)`. The two domains are separate: a host sends
     only host-domain tags and accepts only joiner-domain tags, and the reverse for a joiner.
   - Random tags pad the list to at least 8 and then to a multiple of 8, at most 64, in random order. If there
     are more than 64 real tags, ticket tags come first, then candidates: current members, then removed devices
     (most recently removed first). In a circle of more than about 60 devices, the last ones cannot recognize
     each other over Bluetooth.
   - Whenever the candidates or tickets change (the roster changed, a ticket was made, a join started or ended),
     a new `AUTH` is sent on every keyed link. A receiver adds new tags to those it already has, up to 256 per
     link.
4. **Recognition.** Roles are one byte: central `1`, peripheral `2`. For each of its own candidates c′, a device
   computes the tag c′ would send in the peer's role; if that tag is among the peer's tags, the peer is c′. A
   joining device also recognizes the ticket's host by the host-domain ticket tag.
5. **Pairing.** After recognizing the host, a joining device sends `INTRO{its device ID}` inside the encrypted
   channel. The host accepts the link for that ID only if the peer's `AUTH` contains the joiner-domain tag of a
   ticket of this host that is live right now **and** the static tag computed for the ID in `INTRO` (the joiner
   treats the host as a candidate, so it sends that tag). A link recognized through `INTRO` is kept for the
   length of a pairing (pairing response timeout + 60 s); after that it is closed (without a ban) unless the
   device has become a candidate.
6. **Timeout.** A link not recognized within 10 seconds is closed; both sides enforce this. Whether the close
   carries a ban depends on how far the handshake got:
   - The peer's `HELLO` and `AUTH` arrived and decrypted, no tag matched and no joiner tag for one of this
     device's tickets was shown: it is somebody else's device. `Disconnect{ban: true}`; the native layer does
     not connect to that advertiser for 10 minutes.
   - No `HELLO`, no (decryptable) `AUTH`, or a ticket shown without an `INTRO`: more likely a failing link or
     device. `ban: false`; the native layer backs off for 30 seconds.
   - A link that reflected this device's own ephemeral key (step 1) is banned immediately.
7. **Candidates** are every device the device roster has a record of, present or removed, plus the host of a
   join in progress. The Bluetooth layer makes **no membership decisions**: once a link is recognized, the
   normal connection protocol runs over it, and the roster exchange at the start of that connection decides
   whether the session stays (see [membership.md](membership.md)). When the connection layer closes a device's
   session, its link is closed too (`ban: false`). A device whose ID disappears from the roster loses its links.

Only recognized links carry QUIC packets. Before recognition, the peer receives nothing from this device but its
`HELLO` and `AUTH`.

### 4.1 Security properties

Recognition only decides which link a packet is sent on. Membership, end-to-end encryption and refusing
removed devices are enforced by the QUIC handshake and the protocols above it, exactly as on Wi-Fi. A Bluetooth
link is treated as an untrusted cable. See [security.md](security.md) for the overall model.

- **Knowing a device ID does not let anyone confirm the device is nearby.** A stranger who connects completes
  the ephemeral key exchange and decrypts this device's `AUTH`, but the tags are derived from static keys or
  ticket secrets it does not have; they are indistinguishable from random and differ per link. Nothing is signed,
  so there is no signing oracle. Device IDs never appear on the air in plaintext.
- **A passive listener** sees only the two ephemeral keys and ciphertext. `AUTH`, `INTRO` (the new device's ID)
  and QUIC packets (whose SNI contains device IDs) are all encrypted.
- **A man in the middle** who replaces the ephemeral keys ends up with different channels and a different `th`
  on each side; tags do not match and neither side recognizes anyone. A relay without keys can forward
  ciphertext unchanged and thereby become the Bluetooth path between two devices without seeing content.
- **Reflection** is refused (step 1). Even without that check, tags bind the sender's ID and ticket tags have
  separate host and joiner domains, so a device's own `AUTH` replayed back is never taken for a member or a
  ticket holder.
- **Circle size** leaks only coarsely to an active connector: the tag count is one of 8, 16, …, 64.
- **`max_chunk` in `HELLO`** is unauthenticated. Raising it only truncates that link's messages (equivalent to
  not forwarding); lowering it only slows the link.
- **A ticket holder** (someone who saw the QR code) can, while the ticket is live, pose as the host to the
  joining device, which then sends it `INTRO` with its own device ID. The holder can also attach the host's link
  to its own ID through `INTRO`. This only affects where packets are sent; pairing still requires a QUIC
  handshake with the host's device key. Claiming someone else's device ID is not possible.
- **A removed device** is still a candidate and can link, but the connection protocol closes its session after
  the roster exchange (which is how it learns it was removed). It receives no content, and rejoining needs a
  valid pairing code.
- **Forward secrecy** holds for content (ephemeral keys). Someone who later obtains a static device key can
  recognize the tags in recorded links.

## 5. Core behavior (`crates/ferrybeam-core`)

The public API (`Node::ble_attach`, `Node::ble_detach`, `Node::ble_event`, `NodeConfig::enable_ble`) is in
[core-api.md](../reference/core-api.md). Implementation: `src/ble.rs` (contract types), `src/ble_link.rs`
(fragmentation, reassembly, handshake; pure logic), `src/ble_mgr.rs` (link table, on/off policy, iroh transport
and path selector).

### 5.1 Manager and transport

- The Bluetooth manager lives on the node, not on the iroh endpoint, so links survive the endpoint being rebuilt
  (for example when the relay setting changes). Driver commands go out in order through one task; the core never
  holds a lock while calling the driver. `ble_attach` and `ble_detach` clear the link table.
- The transport ID is `0x4642_4c45` (`"FBLE"`). A Bluetooth address is the transport ID plus the peer's 32-byte
  device ID; the local address is the device's own ID. Addresses are stable, so when a link is replaced the QUIC
  connection carries on. Sending uses the single recognized link to that device; with none, the packet is dropped
  (as on an unreachable network). GSO batches are split into segments. `max_transmit_segments` reports the
  maximum, because iroh takes the minimum over all transports and reporting 1 would disable GSO for IP.
- The transport and the path selector are added to the endpoint only when `enable_ble` is set; otherwise iroh
  behaves exactly as without Bluetooth.
- MTU: iroh's path MTU discovery runs as on any path (from 1200 bytes); every packet is chunked, so no limit is
  needed.

### 5.2 Dialing and one link per pair

- A device's dial address includes its Bluetooth address whenever a recognized link exists. When a link is
  recognized, that device's dial loop is woken.
- While joining, the ticket's host is registered as a candidate. As soon as Bluetooth recognizes the host, the
  joiner dials it with a Bluetooth-only address in parallel with the other dial attempts; whichever succeeds
  first wins. A ticket without any reachable address is not reported as unreachable while Bluetooth is available.
- Two devices often connect in both directions. When a second recognized link to the same device appears, both
  sides keep the link whose central is the device with the smaller device ID and close the other
  (`ban: false`); each side knows both IDs and its own role, so both pick the same link. If both links have the
  same orientation, the one recognized first is kept. Packets that arrive on the dropped link before it closes
  are still accepted.

### 5.3 Path selection

`TieredPathSelector` ranks paths by tier: IP > relay > Bluetooth, switching across tiers immediately. Within a
tier it follows iroh's default selector: lowest RTT wins, IPv6 gets a 3 ms advantage, and a new path must be at
least 5 ms faster to replace the current one. When the selected path is Bluetooth, the connection state is
`ConnState::Bluetooth` and the diagnostic path name is `"ble"`. Before any path is selected the state is judged
conservatively: relay if there is a relay path, else Bluetooth if there is a Bluetooth path, else direct only for
IP paths, and relay when there is no path at all. See [connectivity.md](connectivity.md) for the other tiers.

Moving back from Bluetooth to IP needs no redial. After the connection is up, iroh exchanges IP candidate
addresses over the existing path (Bluetooth included) through QUIC's NAT traversal extension and the dialing side
starts hole punching; this is triggered when the connection is established, when candidates or local addresses
change (after `network_changed`), every 5 seconds while candidates change, and every 60 seconds when no good IP
path exists. A punched IP path is added to the same connection and the tiered selector picks it. This is why the
custom selector is required: iroh's default would keep the lower-RTT path even if that is Bluetooth.

### 5.4 When Bluetooth runs

The core evaluates once per second, and immediately when a ticket is made or a join starts. It sends
`Start{scan}` or `Stop` only when the decision changes.

Bluetooth is **urgent** when a pairing ticket is live (the host does not know who will come), a join is waiting
for a link to its host, or a session that runs over Bluetooth has lost its link (so the QUIC connection can
continue on a new link). Urgent means `Start{scan: true}`.

Otherwise Bluetooth runs only to look for **missing members**: members with neither a live session nor a
recognized link. A device that already has a recognized link needs no more scanning or advertising; restarting
makes some platforms (Windows) advertise under a new address, which the other side then treats as a new device.
With no missing member, Bluetooth is stopped.

While it only looks for missing members, the device is in a **search**: advertising never stops and existing
links stay, but scanning follows a schedule, because scanning costs battery and advertising hardly does (one
side always advertising is enough for the other to find it in its next scan window):

| Time since the search began | Scanning |
|---|---|
| 0 – 5 min (`ble_scan_continuous`) | all the time |
| 5 – 30 min (until `ble_scan_slow_after`) | 10 s (`ble_scan_window`) at the start of every 60 s (`ble_scan_period`) |
| after 30 min | 10 s at the start of every 180 s (`ble_scan_slow_period`) |

The values are `Tuning` fields. At the start of each search a random jitter stretches the periods by 0–10 %, so
two devices on the same schedule do not stay out of phase. Window edges are accurate to about one second.

A search starts over (continuous scanning again) when:

- Bluetooth was not searching at the previous evaluation (it was off or urgent). Making a ticket and starting a
  join pass through "urgent", so they naturally restart the search afterwards.
- A ticket is made, a join starts, `Node::network_changed` is called, `ble_attach` is called, or the adapter
  goes from unavailable to available. Repeated `Adapter{on: true}` reports are not a change; the first report
  after attaching does not count either.
- A member is missing that was not missing at the previous evaluation. Members coming back do not restart it.

The schedule (`search_scans`) and the decision (`decide`) are pure functions in `ble_mgr.rs`.

### 5.5 Closing links

- **Unused links.** When a device's live session has used a non-Bluetooth path for 2 minutes in a row, its
  Bluetooth links are closed without a ban, and any new link to it is closed at the next evaluation for as long as
  the session stays elsewhere. The native layer's 30-second backoff limits reconnection attempts to one per
  30 seconds. A ban is not used because a link closed just before Wi-Fi drops would then be lost for 10 minutes.
  A session that relies on Bluetooth never loses its link.
- **Adapter off.** `Adapter{on: false}` means every link is gone; the link table is cleared.
- **Shutdown.** `Node::shutdown` closes the endpoint first (so closing packets can still use Bluetooth), then
  detaches the driver.
- The core does not probe whether a link still works. It relies on the native layer (`LinkDown`, driven by the
  system's supervision timeout) and on `Adapter{on: false}`.

## 6. Flow control

Each link has at most 16 chunks handed to the native layer and not yet confirmed by `Sent` (a chunk the native
layer failed to send also counts as sent). Each link queues at most 48 packets; beyond that, new packets are
dropped and QUIC's congestion control slows down. Received packets wait in a queue of 256 for the endpoint; more
are dropped. The native layer sends one chunk at a time as the system's callbacks allow (Windows: up to 6 per
link in flight, section 8.3).

| Constant | Value | Where |
|---|---|---|
| Send window per link | 16 chunks | `ble_mgr.rs` `WINDOW` |
| Packet queue per link | 48 | `MAX_QUEUED_PACKETS` |
| Receive queue | 256 packets | `RX_QUEUE` |
| Recognition timeout | 10 s | `RECOGNIZE_TIMEOUT` |
| Unused-link timeout | 120 s | `UNUSED_LINK_AFTER` |
| Own ephemeral keys remembered | 64 | `OWN_EPHEMERALS` |
| Tags per `AUTH` / kept per link | 64 / 256 | `ble_link.rs` `MAX_TAGS` / `MAX_PEER_TAGS` |
| Chunk size | 20 – 509 bytes | `ble.rs` |
| Central / peripheral links (native) | 4 / 8 | each native file |
| Connection setup timeout (native) | 10 s | each native file |
| Retry backoff / ban (native) | 30 s / 10 min | each native file |

## 7. Bridge and Dart

The bridge (`app/rust`) exposes the core one to one through flutter_rust_bridge:

```rust
FbConfig.enable_ble: bool
enum FbBleCommand { Start { scan: bool }, Stop, Send { link: u32, data: Vec<u8> }, Disconnect { link: u32, ban: bool } }
FbNode::ble_attach(sink: StreamSink<FbBleCommand>)   // the core's BleDriver pushes commands into the stream
FbNode::ble_detach()
FbNode::ble_adapter(on) / ble_link_up(link, central, max_chunk) / ble_link_down(link)
       / ble_chunk(link, data) / ble_sent(link, count)       // synchronous, return at once
```

The driver implementation is in `app/rust/src/ble.rs`, outside `api/` so the code generator does not parse it.

`app/lib/platform/ble_bridge.dart` (`BleBridge`) connects that stream and those calls to the method channel
`app.ferrybeam/ble`, one to one, with no logic of its own. Commands are not awaited (platform messages keep
their order); a `PlatformException` is logged and the core recovers through its own timeouts. `attach` calls
the native `reset` before handing the channel to the core, and `detach` calls it again, so the native side never
keeps links of a previous node (for example after a hot restart). If the platform has no handler
(`MissingPluginException`), Bluetooth stays off silently. The bridge exists only with `RustBackend`; with
`FakeBackend` and in widget tests `AppController.ble` is null. `main.dart` sets `enableBle: true` on every
platform.

**Permission** (Android, iOS and macOS show a system dialog; Windows has none). Following the rule of no
questions on first launch, `AppController` (the "bluetooth" section) does not ask at startup. `main` calls
`enableBluetooth()` once the node runs; the permission request goes through `AppController.systemDialog`, which
shows one system dialog at a time, so it never appears together with the notification question. If the native
`permission` is already `granted`, the bridge attaches at once and the core decides when to start. If it is
`needed`, `requestPermission` is called once, the first time the user opens "Add a device" or once the circle has
another device (checked at startup and whenever the circle changes). That it was asked is recorded in
`<data dir>/ui-ble.json`; after that the dialog is shown again only when "Add a device" opens while the device
has no network, because Bluetooth is then the only way to the other device (`requestPermission` is called whenever
`permission` is `needed` or `denied`; where the system no longer shows its dialog it answers `denied` at once). If
the user later grants the permission in system settings, the next check attaches. Without the permission Bluetooth
is silently unavailable and everything else works. There is no Bluetooth-specific UI text apart from the connection
state and pairing error messages.

## 8. Native contract

Method channel `app.ferrybeam/ble`, standard codec.

### 8.1 Dart → native

| Method | Arguments | Returns | Meaning |
|---|---|---|---|
| `permission` | — | `"granted"` / `"needed"` / `"denied"` / `"unsupported"` | Query only; never shows UI. |
| `requestPermission` | — | `"granted"` / `"denied"` / `"unsupported"` | Shows the system dialog where there is one and returns after the user answers. Windows answers at once. |
| `start` | `{scan: bool}` | null | Advertise; with `scan: true` also scan and connect automatically. `scan: false` stops scanning only; advertising and existing links stay. Idempotent; while running, another `start` only switches scanning (on `true`, scanning starts immediately). A missing argument means `true`. When Bluetooth is unavailable, report `adapter{on: false}` and start by itself, with the last `scan`, once it becomes available. |
| `stop` | — | null | Stop advertising and scanning; existing links stay. Idempotent. |
| `reset` | — | null | Stop advertising and scanning, close and forget every link, clear bans and backoffs. No `linkDown` needed. |
| `send` | `{link: int, data: Uint8List}` | null | Queue one chunk. |
| `disconnect` | `{link: int, ban: bool}` | null | Close the link; with `ban`, do not connect to that advertiser for 10 minutes. |

### 8.2 Native → Dart (always on the platform main thread)

| Method | Arguments | Meaning |
|---|---|---|
| `adapter` | `{on: bool}` | Bluetooth usable / unusable (off, no permission, no adapter). `false` means every link is gone. The same value may be reported repeatedly; the core acts only on changes. |
| `linkUp` | `{link: int, central: bool, maxChunk: int}` | The link carries chunks in both directions. |
| `linkDown` | `{link: int}` | The link is gone. |
| `chunk` | `{link: int, data: Uint8List}` | One chunk received. |
| `sent` | `{link: int, count: int}` | `count` more chunks were handed to the Bluetooth stack, in order. May be batched. |

### 8.3 Required behavior

- `link` numbers are assigned by the native layer, increase within the process and are never reused.
- While `scan` is false, no timer (Apple's periodic rescan, Android's scan refresh) and no retry may start
  scanning, and scan results are not used to connect. Connections already being set up complete. After `reset`
  the default (scanning) applies again.
- A repeated `start` has no side effect. A native layer should report `adapter{on: true}` only when availability
  actually changes; the core tolerates repeats.
- **Central:** scan filtered on the service UUID. On finding an advertiser that is not banned, not being
  connected or already linked, and while fewer than 4 central links exist, connect. Then negotiate the largest
  MTU (Android requests 517), discover the service and subscribe to TX notifications; report
  `linkUp{central: true}` only when all of that succeeded. If it does not finish within 10 seconds, give up and
  leave that address alone for 30 seconds.
- **Peripheral:** publish the service of section 3.1 and advertise. When a central subscribes to TX, report
  `linkUp{central: false}` with `maxChunk` = the connection's current MTU minus 3 (20 if no exchange happened).
  When it unsubscribes or disconnects, report `linkDown`. At most 8 peripheral links; this limit is separate from
  the central one so strangers connecting in cannot stop a device from connecting out.
- **Data:** a central receives TX notifications and writes RX (without response); a peripheral receives RX
  writes and sends TX notifications. Each link has one FIFO queue, sent one chunk at a time as the system
  allows, each confirmed with `sent`. Exception: Windows keeps up to 6 chunks per link in flight, issued in queue
  order, because one at a time yields only one chunk per connection interval.
- `maxChunk` is at most 509. The native layer never interprets, merges or splits chunks.
- After the core closes a central link (with or without ban), and after a failed or timed-out setup, do not
  connect to that address for 30 seconds, so a link closed to save power is not immediately reopened. A link that
  drops unexpectedly (supervision timeout, peer disconnect) is reconnected as soon as it is seen again.
- `ban` is best effort: it is keyed on the Bluetooth address, which the system rotates (about every 15 minutes),
  and a peer may connect in from an address other than the one it advertises. The real gate is the core's
  handshake; the ban only avoids pointless connections.
- `maxChunk` is fixed at `linkUp`. A central must therefore negotiate the MTU before subscribing (Apple platforms
  negotiate on their own at connection time). On Windows and Apple platforms, a peripheral whose central
  subscribes while the MTU is still the default waits up to 1 second for a larger MTU before reporting `linkUp`,
  buffering chunks that arrive meanwhile and reporting them afterwards in order. Android as a peripheral reports
  at once (often 20), because the system may never pass the MTU callback to the app; the effective chunk size is
  then exchanged in the handshake (section 3.2).
- On Windows and Apple platforms a peripheral cannot drop a connected central. There `disconnect` abandons the
  link: it reports `linkDown` and ignores that central's data until it unsubscribes (and for 10 minutes on
  resubscription with `ban`). The other side closes the link through its own recognition timeout.
- On Windows, `GattServiceProvider.StopAdvertising` also withdraws the service, which immediately breaks
  connected centrals. So on Windows `stop` only stops scanning while peripheral links exist, and advertising
  stops when the last of them ends. `start` leaves advertising alone if it is already on (restarting it changes
  the advertising address and breaks connected peers).
- When the adapter is switched off or the permission is withdrawn: report `linkDown` for every link, then
  `adapter{on: false}`. When it comes back and `start` is in effect, restart automatically.
- Logs record state changes only (link numbers, phases, `maxChunk`), never data. No debug entry points in builds
  for users.

### 8.4 Platform implementations

| Platform | File | Notes |
|---|---|---|
| Android | `app/android/app/src/main/kotlin/app/ferrybeam/BleLink.kt` | Android 12+; manifest declares `BLUETOOTH_SCAN` (with `neverForLocation`), `BLUETOOTH_ADVERTISE`, `BLUETOOTH_CONNECT` and the optional `bluetooth_le` feature. All state on the main thread. Restarts the scan every 25 minutes and keeps under Android's limit of five scan starts per 30 seconds. Reports `adapter` on every `start`. |
| Windows | `app/windows/runner/ble_link.{h,cpp}` (C++/WinRT) | Central: `BluetoothLEAdvertisementWatcher` + `BluetoothLEDevice`/`GattSession`; peripheral: `GattServiceProvider`. Restarts a failed scan or advertisement with doubling delays (5 s up to about 5 min). Reports `adapter` only on real changes and on the first `start` after `stop`/`reset`. |
| iOS, macOS | `app/ios/Runner/BleLink.swift`, `app/macos/Runner/BleLink.swift` (CoreBluetooth) | The two files are identical; keep them so. Managers are created only on `requestPermission` (or `start` once allowed), because creating one triggers the permission dialog. Rescans every 15 s when needed (discovery reports each peripheral once per scan). Reports `adapter` on every `start`. Both apps declare `NSBluetoothAlwaysUsageDescription`. |

Native log lines: Android logcat tag `FerryBeam` with prefix `ble:`; Apple `NSLog` with prefix `FerryBeam: ble:`
(Console.app, or `log stream --predicate 'eventMessage CONTAINS "FerryBeam: ble"'` on a Mac); Windows
`OutputDebugString` with prefix `[ferrybeam ble]` (DebugView). The core logs `bluetooth started scan=…`,
`bluetooth stopped`, adapter changes and why unrecognized links were closed to the persistent log (see
[app.md](../development/app.md#logs-and-connection-diagnostics)).

## 9. Testing

- `ble_link` unit tests: fragmentation and reassembly (chunk sizes, truncation, reordering, oversize, unknown
  types), handshake (members recognize each other, pairing through ticket and `INTRO`, forged IDs and missing
  ticket tags refused, strangers learn nothing, tampered/replayed/reordered/reflected ciphertext refused, MITM
  recognizes no one, `AUTH` padding and cap, both sides keep the same link).
- `ble_mgr` unit tests: the scan schedule and the search decisions.
- `tests/ble.rs`: nodes wired through an in-memory "radio" (244-byte chunks, about 100 KB/s each way, links can
  be cut, adapters switched off) with no IP transport: pairing and transfer over Bluetooth only, resuming after a
  link drop, a stranger banned after about 10 s, simultaneous links reduced to one, chunk size negotiation, the
  scan schedule as seen by the driver.
- `tests/review_ble.rs`: regression tests for the security properties of section 4.1.
- Dart: `app/test/ble_bridge_test.dart` (mapping in both directions, silent without a native side).
- Hardware scripts are described in [testing.md](../development/testing.md).

## 10. Limitations

- **iPhone: foreground only.** A suspended FerryBeam on iOS neither advertises nor scans.
- **No link liveness check.** A keyless relay that keeps both radio connections alive but stops forwarding, or
  drops selectively, is not detected by the core; the Bluetooth path stays broken until the devices leave its
  range. The same relay, if it can reach both devices and forwards one real handshake, can influence which of two
  links each side keeps, so both sides may drop the good link. The effect is limited to the Bluetooth path;
  content is not exposed.
- **Ticket holders during pairing.** A ticket holder can connect to the joining device first, with the
  orientation that is kept, so the joiner keeps that link and drops the link to the real host. If Bluetooth is
  the only path, pairing then times out (it never pairs with the wrong device).
- **Large circles.** Beyond about 60 devices in one circle, the last devices of the candidate list cannot
  recognize each other over Bluetooth.
- **Custom construction.** The link handshake combines standard primitives (X25519, BLAKE3, ChaCha20-Poly1305)
  in a design of its own; it is not an established standard protocol.
- **Throughput depends on roles.** A link where a Windows PC is the peripheral is markedly slower from phone to
  PC (the connection parameters cannot be changed from the Windows side) than one where the PC is the central.
  The core does not prefer either orientation.
- **Untuned parameters.** The timeouts, backoffs, link limits and the send window are reasonable starting values,
  not tuned across many devices.
- No L2CAP channels, no hotspot set up over Bluetooth, no Android 11 or earlier.
