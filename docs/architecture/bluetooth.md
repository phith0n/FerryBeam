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
- All app platforms take part: Android, Windows, iOS, macOS and Linux. The command-line client does not use
  Bluetooth.
- Only BLE GATT is used: it is the one mechanism that all of them offer in both roles (central and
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
| Linux | BlueZ (the `bluetooth` service, reached over the system D-Bus), 5.76 or later for more than one device connected in at a time (Ubuntu 26.04 has 5.85), and an adapter that supports both LE roles. No permission: BlueZ's D-Bus policy lets the programs of a logged-in user use it. Older BlueZ: see section 10. |

## 2. Structure

```mermaid
flowchart TB
    UI["UI (Dart)<br/>asks for the permission once"]
    Bridge["Bridge<br/>app/rust/src/ble.rs, api/node.rs<br/>app/lib/platform/ble_bridge.dart"]
    Core["Core: crates/ferrybeam-core/src<br/>ble.rs (contract types)<br/>ble_link.rs (chunks, handshake)<br/>ble_mgr.rs (links, on/off policy, iroh transport)"]
    Native["Native layer<br/>BleLink.kt / ble_link.cpp / BleLink.swift / ble_linux.rs<br/>advertise, scan, connect, move chunks"]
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
iroh's compatibility promise, so `iroh` is pinned to an exact version (`=1.7.0`) in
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
   current one), someone is reflecting this device's messages between links, and the link is closed at once.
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
6. **Timeout.** A link not recognized within 10 seconds is closed, however far the handshake got; both sides
   enforce this. The native layer backs off for 30 seconds. The core never asks for a ban, here or anywhere else
   (`ban: false`): a ban is keyed on a Bluetooth address, which does not stop anyone who means harm and can keep
   one of the user's own devices away.
   While this device shows a pairing code or a join is in progress, the timeout does not apply to a link whose
   handshake is complete (`HELLO` and `AUTH` received): only the code, once used, tells whether the device behind
   the link is the one being paired. Such a link is closed when neither holds any more. A link without a complete
   handshake is closed after 10 seconds in any case.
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
  The join waits for Bluetooth 25 seconds longer than the dial timeout (20 s), so that it outlasts the native
  layer's 30-second backoff after a link to the host was closed.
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

Moving back to the relay, and out of a state hole punching does not get out of, needs a push from the core
(`relay_return_task` in `net.rs`). The rule: **for as long as a session has no path but Bluetooth while this device is
connected to its home relay, the device keeps trying to give it a network path.** Both devices follow it, so the
session returns as soon as an attempt of either gets through.

iroh thinks again about the paths to a device only when a connection to it is made or one of its paths opens, and has
no call for either. A session dialed over Bluetooth while there was no network would therefore not get the relay, and
a path that died can stay the chosen one, which sends every connection this device makes nowhere, while one the other
device makes still arrives. That is why both sides try.

- **What:** the device makes a transfer connection to the member, asks nothing on it, and closes it as soon as the
  session has a network path, or after 10 seconds. The new connection opens the relay, and the path selector moves the
  session there. The session itself is never closed by this.
- **When:** after news, checks follow at pauses of 1, 5, 15, 30 and 60 seconds; without news, one every
  `Tuning::bluetooth_return_period`. News is: the home relay connected, `network_changed` or `check_presence` was
  called, or a device within Bluetooth reach sent a `Ping` ([connectivity.md](connectivity.md) says when one is
  sent). A check that finds no session on Bluetooth alone does nothing. The checks go on all the same: a path of the
  old network counts as open until it times out (15 seconds, a relay path 30), and only then is the session left
  with Bluetooth alone.
- **Never** under the `Offline` policy, which has no relay.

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
| Recognition timeout (section 4, step 6) | 10 s | `RECOGNIZE_TIMEOUT` |
| Wait of a join for Bluetooth | dial timeout + 25 s | `pair.rs` `BLE_JOIN_EXTRA` |
| Unused-link timeout | 120 s | `UNUSED_LINK_AFTER` |
| Own ephemeral keys remembered | 64 | `OWN_EPHEMERALS` |
| Tags per `AUTH` / kept per link | 64 / 256 | `ble_link.rs` `MAX_TAGS` / `MAX_PEER_TAGS` |
| Chunk size | 20 – 509 bytes | `ble.rs` |
| Central / peripheral links (native) | 4 / 8 | each native file |
| Connection setup timeout (native) | 10 s (Linux, with a device that is not paired: 40 s from when the radio connection is up, section 8.4) | each native file |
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

**Permission** (Android, iOS and macOS show a system dialog; Windows and Linux have none). Following the rule of no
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
| `disconnect` | `{link: int, ban: bool}` | null | Close the link; with `ban`, do not connect to that advertiser for 10 minutes. The core always sends `ban: false` (section 4, step 6). |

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
  leave that address alone for 30 seconds. Linux gives a connected device that is not paired more time
  (section 8.4), because the system's pairing may be waiting for the other device's user. Linux does not
  connect to an advertiser that BlueZ reports as paired at all: such a device connects to the computer instead
  (section 8.5).
- **Peripheral:** publish the service of section 3.1 and advertise. When a central subscribes to TX, report
  `linkUp{central: false}` with `maxChunk` = the connection's current MTU minus 3 (20 if no exchange happened).
  When it unsubscribes or disconnects, report `linkDown`. At most 8 peripheral links; this limit is separate from
  the central one so strangers connecting in cannot stop a device from connecting out. Someone else's FerryBeam
  device nearby can hold one of the links while the pairing page is open (section 4, step 6). Linux registers the
  service again in the few cases where BlueZ would otherwise not let a central link again (section 8.5);
  advertising goes on meanwhile.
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
  handshake. The native layers implement `ban` although the core always sends `false`.
- `maxChunk` is fixed at `linkUp`. A central must therefore negotiate the MTU before subscribing (Apple platforms
  negotiate on their own at connection time). On Windows and Apple platforms, a peripheral whose central
  subscribes while the MTU is still the default waits up to 1 second for a larger MTU before reporting `linkUp`,
  buffering chunks that arrive meanwhile and reporting them afterwards in order. Android as a peripheral reports
  at once (often 20), because the system may never pass the MTU callback to the app; the effective chunk size is
  then exchanged in the handshake (section 3.2).
- On Linux a peripheral drops a central by disconnecting the device. On Windows and Apple platforms a
  peripheral cannot drop a connected central. There `disconnect` abandons the
  link: it reports `linkDown` and ignores that central's data until it unsubscribes (and for 10 minutes on
  resubscription with `ban`). The other side closes the link through its own recognition timeout, or, while it
  shows a pairing code or joins, once that is over (section 4, step 6).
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
| Linux | `app/rust/src/ble_linux.rs` (the `bluer` crate, BlueZ over D-Bus), reached from `app/linux/runner/ble_channel.cc` | The native layer is Rust in the bridge library; the runner only answers the method channel and passes each call to the library's C entry points, and the library's events back to Dart on the main thread. Peripheral: a GATT application and an LE advertisement registered with BlueZ; each central gets its own notify and write sockets (`AcquireNotify` / `AcquireWrite`), which also tell the MTU (from BlueZ 5.76; see section 10 for older versions). BlueZ picks the application's attribute handles, new ones at each registration (section 8.5; section 10 explains why they are not fixed and how many registrations fit). A registration BlueZ refuses is tried again after 5 seconds, doubling up to about 5 minutes; the service has a back-off of its own, which a failing scan or advertisement does not delay, and the advertisement is registered only while the service is. A `RegisterApplication` call that BlueZ has not answered within 10 seconds counts as failed but is left to finish, and no other registration starts meanwhile; if it succeeds late, the service is removed again at once. After any removal of the service the next registration waits 250 milliseconds, so that BlueZ has removed the old service before a new one appears. Central: discovery filtered on the service UUID, then the same two sockets from the other side; a device BlueZ reports as paired is not connected to (section 8.5). The radio connection has 10 seconds to come up; once it is up, the rest of the set-up may take another 40 seconds when the device is not paired (BlueZ may start the system's pairing a second or two after connecting, section 8.5; until it ends no GATT traffic gets through, and the kernel gives a pairing 30 seconds), so up to 50 seconds in all, and must fit in the same 10 seconds when it is. BlueZ negotiates the MTU itself. A central's write socket only exists from its first write, so writes that arrive before the subscription has been handled are kept (by address) and delivered right after `linkUp`. Until that socket has opened (at most 2 seconds), a peripheral link sends nothing to its central: BlueZ keeps the writes that arrive while it asks for the socket as pointers into its receive buffer, so a second write in that moment overwrites the first (section 10); held back this way, the central's `HELLO` is its only write in that moment, since a central sends nothing else before it has this side's `HELLO`. Chunks are written to and read from the sockets directly: `bluer`'s own writers refuse anything longer than MTU − 5, and its readers cut off anything longer than the MTU they were given (the notification reader MTU − 5; a central's write reader the MTU BlueZ had at the central's first write, which an MTU exchange may raise later), while BlueZ carries MTU − 3. A central over the limit or banned is refused by disconnecting it. Whether BlueZ runs is asked of the bus (`GetNameOwner`), never of BlueZ itself, which would make D-Bus start a stopped `bluetooth` service; the adapter's settings (power, name, discoverable, pairable) are never changed by FerryBeam (BlueZ makes the adapter pairable while FerryBeam's pairing agent is the default one, section 8.5). When the last link or connection attempt that uses a device's connection ends (or, while a pairing that FerryBeam's agent let through is still running, when that pairing ends, section 8.5), a paired device that FerryBeam has reason to treat as a member's is disconnected, whichever side made the connection and whatever the link's role: BlueZ keeps a paired device's connection otherwise, and a later link on that idle connection may find the device's services no longer resolved. A device counts as a member's once, in the running app, a link with its address was recognized as a member's (seen each time the native layer looks at BlueZ, every 3 seconds while Bluetooth is in use, when a link ends on its own, and when the agent answers a pairing request) or the agent let a pairing with it through. This memory has no time limit, holds at most 64 devices (the one seen longest ago makes room) and is forgotten, like the addresses of section 8.5, on `reset`, when the adapter or BlueZ goes away (every connection is gone then) and when the core attaches or detaches; it is not stored, and after a restart a member's device is recognized again on its first link. Any other device may be the user's own headset or phone, so FerryBeam leaves what the user set up alone: a connection that already existed when FerryBeam's central side used it is left alone; a device FerryBeam's central side connected to is removed from BlueZ's device list, or only disconnected if the user paired or trusted it; and a central that connected in is disconnected unless the user paired or trusted it. `permission` always answers `granted`. Reports `adapter` on real changes (the adapter appearing, disappearing or being switched) and on the first `start` after `stop`/`reset`. |

Native log lines: Android logcat tag `FerryBeam` with prefix `ble:`; Apple `NSLog` with prefix `FerryBeam: ble:`
(Console.app, or `log stream --predicate 'eventMessage CONTAINS "FerryBeam: ble"'` on a Mac); Windows
`OutputDebugString` with prefix `[ferrybeam ble]` (DebugView); Linux the persistent log, as
`ferrybeam_bridge::ble_linux`. The core logs `bluetooth started scan=…`,
`bluetooth stopped`, adapter changes, why unrecognized links were closed (with the number of chunks the link
received) and, for a link not recognized yet, its first six chunks or messages that lead nowhere or a `HELLO`
received or refused (type byte and lengths only) to the persistent log (see
[app.md](../development/app.md#logs-and-connection-diagnostics)).

### 8.5 Linux: the system's pairing

FerryBeam's service asks for no pairing, but on Linux a pairing can start anyway, and the link depends on how
it ends:

- BlueZ reads some things from every device it is connected to, whichever side connected (its battery plugin
  reads the Battery Level). A device that answers "Insufficient Authentication" — an iPhone does — makes BlueZ
  start the system's pairing by itself, and the phone asks its user ("Bluetooth Pairing Request").
- BlueZ disconnects a device two seconds after a pairing with it failed, and without an answer the kernel ends
  the link after 30 seconds.
- A pairing fails when no pairing agent confirms it. A desktop has one only while its Bluetooth settings are
  open (GNOME) or all the time (KDE, blueman). Without a default agent the adapter does not take part in
  bonding at all.
- BlueZ has no setting per device or per program for any of these steps (starting `bluetoothd` with
  `-P battery` removes the cause for the whole system and needs administrator rights).

So the pairing has to succeed once. The bond then encrypts later connections from the start, the protected
read succeeds, and nobody is asked again.

**The agent.** While Bluetooth is in use (`start` is in effect or a link exists) and the adapter is not
pairable — the sign that no other program's agent is in charge — the native layer registers an
`org.bluez.Agent1` object (`/app/ferrybeam/agent`, capability `DisplayYesNo`) on a bus connection of its own
and makes it the default agent. BlueZ then makes the adapter bondable and gives it the default agent's
capability as its IO capability. If the adapter is pairable already, another agent (the desktop's) is the default
one: it is not pushed aside, it asks the computer's user, and FerryBeam registers nothing. The agent is removed
when Bluetooth is no longer in use, and registered again after BlueZ restarts: bluetoothd does not reset the
adapter's pairable flag when it starts, so after a restart that took FerryBeam's agent away, the flag is not
taken as another agent's until FerryBeam's is registered again. A registration that fails is tried again after
5 seconds, the wait doubling with each further failure up to about 5 minutes (back to 5 seconds after BlueZ
restarts).

**What it answers.** `RequestAuthorization` and `RequestConfirmation` are answered yes only when all of this
holds: the call comes from BlueZ's bus name; the device is on the adapter FerryBeam uses; and either

- a link with that device's address exists that the core recognizes as a **member of the circle right now**
  (`Node::ble_link_member`: not a removed device, not one that is still joining), or
- a link with that address was seen to be a member's **within the last 5 minutes**.

The second rule exists because BlueZ starts the pairing one or two seconds after a connection comes up, usually
before the link's handshake (section 4) has finished, and while the pairing is pending the handshake cannot
finish: as a central the phone sends nothing until it is paired, and as a central this side has no sockets yet.
So the link of the first connection is recognized, but its pairing is torn down with the connection, and the
next connection's pairing arrives before that connection's link is recognized. A phone keeps one random
address for about 15 minutes, so the address recognized on the first connection names the device on the next
ones. The native layer learns that a link is a member's by asking the core: for every link each time it looks
at BlueZ and the adapter (every 3 seconds while Bluetooth is in use), for a link that ends on its own just
before it goes, and while it answers a pairing request. A link the core closes itself within less than one such
period may be missed. What it remembers (address and time, at most 64 addresses) is forgotten on `reset`, when
the adapter or BlueZ goes away, and when the core attaches or detaches.

The request may arrive before either rule holds, so the answer waits for one of them for up to 20 seconds; then
it is no, and FerryBeam does not connect to that address for 30 seconds. BlueZ hands its agent one request at a
time, so a request that waits holds up the next one. Every other agent method (a PIN code, a passkey to enter,
service authorization) is refused; a passkey BlueZ asks the agent to display is not shown anywhere, so a device
that would have to type it cannot complete the pairing. A stranger's pairing request that reaches the agent, and
any other pairing that falls to the default agent while FerryBeam's is the default one, is therefore refused.
Not every pairing reaches an agent, though: section 10 lists the classic Bluetooth pairings the kernel accepts by
itself while the adapter is bondable, and what a copied address can get.

**Why `DisplayYesNo`.** The capability decides which pairings the kernel hands to user space. For classic
Bluetooth (BR/EDR) Secure Simple Pairing where neither side requires protection against a man in the middle,
the kernel asks user space only if this computer did not start the authentication and its own IO capability is
not `NoInputNoOutput` (or a link key for the device already exists); otherwise it accepts by itself. With
`NoInputNoOutput`, any device that can make a classic connection to the computer could therefore start a
pairing and get a bond without the agent being asked. With `DisplayYesNo`, a pairing the other device starts
always reaches the agent. For LE, the kernel asks user space for every pairing that does not use a passkey,
whichever side starts it.

With an iPhone (which has a keyboard and a display) both sides can now offer protection against a man in the
middle. When either side asks for it (this computer does whenever its kernel starts the pairing), the pairing
is numeric comparison: the
phone shows a 6-digit code with "Pair", and BlueZ asks the agent `RequestConfirmation` with the same code. The agent answers by the rule above and shows nothing; the
code is not compared by anyone. The bond is then recorded as authenticated although nobody checked the code,
so it is in fact no better protected against a man in the middle than one made without a code. Nothing relies on
the bond's strength: what a link carries is sealed by the core (section 4) whatever the pairing is worth, and who
may get a bond through the agent is decided by the core's recognition, not by the pairing. A device that asks for
no such protection gets the yes-or-no question (`RequestAuthorization`) instead, answered the same way.

**Afterwards.** After the yes, the native layer watches whether the device shows as paired (four times a second
for the first 5 seconds, then every second) for up to 40 seconds. Until the pairing has ended that way, the
device's connection is not closed or removed when a link or connection attempt that used it ends: cutting the
connection would fail a pairing that usually completes within about a second, and the phone would ask its user
again. When the pairing has ended, the connection is dealt with as section 8.4 says: a device whose pairing the
agent let through counts as a member's from the yes on, so once paired and without a link it is disconnected.
If the pairing did not complete, the native layer itself bans the address for 10 minutes, in both
directions, so that FerryBeam's own connections do not make the phone ask again and again (the other
device's user declined, or let the request run out) — but not when FerryBeam itself ended a link with the device
(the core closed it) or gave up an outgoing set-up with it by its time limit meanwhile, and not when a `reset` or
the adapter's loss came in between. The log says `paired`, `pairing did not complete; leaving the device alone
for 10 min` or `pairing did not complete after FerryBeam ended the device's link; no ban`. A paired device
stays in BlueZ's device list, and the computer shows in the phone's Bluetooth settings. Its connection is closed
when its last link ends (section 8.4; after the app restarts, once its first link has been recognized), so every
later link starts on a fresh connection, which the bond encrypts from the start without asking anyone.

While the pairing waits for the phone's user, an outgoing link cannot be set up; that is why the set-up with a
device that is not paired has 40 seconds from when the radio connection is up (section 8.4) instead of 10 for
all of it.

**After the bond: the other device connects.** BlueZ handles a paired device differently on both sides of a
link, and in both directions in a way that ends links for good (section 10 has the details):

- As GATT client of a paired device, BlueZ keeps a copy of the device's services. When the device changes them
  (an iPhone or an Android phone does when its Bluetooth is switched off and on), that copy can end up wrong,
  stays wrong across connections and BlueZ restarts, and cannot be refreshed without removing the bond: every
  outgoing set-up then fails at `characteristics`. BlueZ's `Device1.Connect` may also connect a device bonded
  over both kinds of Bluetooth over classic Bluetooth.
- As GATT server, BlueZ remembers for each paired device what it last wrote to TX's configuration descriptor,
  also after the device disconnected, and passes a write on to FerryBeam only when the value changes. A paired
  central that subscribes again with the same value after its link ended is answered "success" and FerryBeam
  never hears of it: no link, for as long as BlueZ runs.

So the Linux side never connects to an advertiser that BlueZ reports as paired (asked right before an attempt
would start, and again at most every 10 seconds per device while it keeps advertising; the log says `not
connecting to a paired device; it connects to this one` once per device each time scanning starts). Every
FerryBeam device scans while it looks for a member, so the paired device connects to the computer, and a link
in that orientation carries both directions. A link the computer set up as central before the bond existed
(the first contact, during which the pairing ran) is kept until it ends; an attempt that was under way when the
device became paired completes or fails as usual.

On the server side, BlueZ forgets those remembered values only when the service is removed. So the native
layer registers the GATT application again (the advertisement stays), but only for these reasons, since each
registration uses up handles in BlueZ (section 10):

- **A paired central's link ended.** When a peripheral link ends (by itself or closed by the core), BlueZ is
  asked whether the link's device is paired at that moment, so a device that paired during the link (the first
  contact) counts too. The same is asked when the computer's central link with a device ends whose own
  subscription became a link since the service was registered: on first contact both devices connect, and the
  core may keep the computer's link and close the device's, whose subscription BlueZ still holds. A device that is not paired loses its remembered value with its connection: a household
  whose devices are not paired with the computer never has the service registered again for this reason. The
  registration waits until the peripheral side is idle: no peripheral link is left, and no central has had a
  write socket without a link for less than 5 seconds (that may be a link in the making: its subscription
  follows its first write). Log: `service removed to register it again (a paired central's link ended)`.
- **Links that received nothing.** BlueZ asks for a central's write socket at its first write; when that
  request is answered after the central's connection has ended, BlueZ never asks again and holds every later
  central's writes until the service is removed (centrals that have a write socket already are not affected).
  Two peripheral links in a row that ended without a write socket opening for them and without a chunk count
  as that; a write socket that opens for any central starts the count again (and withdraws the reason). The
  registration waits until the peripheral side is idle, as above. Log: `2 peripheral links in a row ended
  without receiving anything`, then `service removed to register it again (peripheral links ended without
  receiving anything)`.
- **These two at most once every 10 seconds** together; a reason that comes sooner waits for the rest of the 10
  seconds.
- **A paired central's subscription was swallowed.** A central that BlueZ reports as paired, whose
  subscription became a link since the service was registered, has had a write socket without a link for 5
  seconds. The application is registered again even though that ends the other peripheral links (they connect
  again), at most once every 30 seconds. Log: `write socket of a paired central without a link for 5 s: its
  subscription did not arrive`, then `service removed to register it again (a paired central's subscription
  did not arrive)`. A paired central whose subscription has not become a link since the registration cannot
  have been swallowed: it still writes on a link from before the registration (for example from before the app
  restarted), which only it can end; the log says `write socket of a paired central without a link for 5 s; it
  has not subscribed since the service was registered`. A subscription FerryBeam refused (the central is banned,
  or 8 peripheral links exist) does not count, and nothing is forced for a central that would be refused now
  (`… it would be refused (banned or 8 links)`).

Each time, the peripheral links that are left end (`link N down (peripheral, service registered again; …)`)
and their devices' connections are dealt with as section 8.4 says, as are those of centrals that had a write
socket without a link; the service is registered 250 milliseconds later (`service registered`), at handles
BlueZ picks, which are new each time. Removing and adding the service makes BlueZ tell every paired device
"Service Changed" for the handles concerned: at once to one that is connected, otherwise when it next connects;
such a device then looks the service up again. A central that is connected and is setting up a link at that
moment (it has looked up the service and not yet subscribed, or subscribes while the service is away) fails
that attempt and tries again.

## 9. Testing

- `ble_link` unit tests: fragmentation and reassembly (chunk sizes, truncation, reordering, oversize, unknown
  types), handshake (members recognize each other, pairing through ticket and `INTRO`, forged IDs and missing
  ticket tags refused, strangers learn nothing, tampered/replayed/reordered/reflected ciphertext refused, MITM
  recognizes no one, `AUTH` padding and cap, both sides keep the same link).
- `ble_mgr` unit tests: the scan schedule and the search decisions.
- `tests/ble.rs`: nodes wired through an in-memory "radio" (244-byte chunks, about 100 KB/s each way, links can
  be cut, adapters switched off) with no IP transport: pairing and transfer over Bluetooth only, resuming after a
  link drop, a stranger's link closed after about 10 s and kept while a code is shown, pairing right after such
  a close, simultaneous links reduced to one, chunk size negotiation, the scan schedule as seen by the driver.
- `tests/review_ble.rs`: regression tests for the security properties of section 4.1.
- Dart: `app/test/ble_bridge_test.dart` (mapping in both directions, silent without a native side).
- Linux native layer: unit tests in `app/rust/src/ble_linux.rs` (link bookkeeping, limits, backoff and ban
  timing, what happens to a device's connection when its link ends (a member's paired device and every other
  kind), how a pairing the agent let through is settled, the remembered member addresses and devices, when the
  service is registered again and how often, how its registration waits and backs off, a peripheral link holding
its chunks until its central's first write, reading the socket type
  BlueZ hands out, the C interface's argument handling), run with `cargo test` in `app/rust` on Linux.
- Hardware scripts are described in [testing.md](../development/testing.md).

## 10. Limitations

- **iPhone: foreground only.** A suspended FerryBeam on iOS neither advertises nor scans.
- **Linux: BlueZ before 5.76 serves one central at a time.** With a single device connected in, everything
  works. With two at once:
  - BlueZ 5.69 to 5.75 (Ubuntu 24.04 has 5.72) gives each central its own sockets but sends every notification
    to all subscribed centrals: each device also receives the other link's chunks, which breaks its messages
    apart.
  - BlueZ up to 5.66 (Ubuntu 22.04 has 5.64, Debian 12 has 5.66) has one write socket and one notify socket
    per characteristic for all centrals: a second central gets no link of its own, and what it writes arrives
    in the first one's link. A stranger nearby can use that to break a real device's link, for example by
    writing back a `HELLO` of this computer, which gets the link closed (section 4, step 1).

  Content stays sealed in both cases; the damage is to the Bluetooth path. Links where the Linux computer is
  the central are not affected. The version rules come from reading BlueZ's sources, not from trying those
  systems.
- **Linux: an iPhone (and probably an iPad or a Mac) has to be paired with the computer once.** The first
  time the two use Bluetooth, the phone shows the system's "Bluetooth Pairing Request", usually with a 6-digit
  code that nobody needs to compare (section 8.5). Until its
  user accepts, there is no lasting link: declining ends the connection, and the phone asks again when it next
  connects to the computer by itself (FerryBeam on the computer stays away for 10 minutes, but cannot keep the
  phone from connecting, and BlueZ starts the pairing on every connection). Android phones do not protect what
  BlueZ reads and are not asked.
- **Linux: a pairing removed on one side only.** If the bond is deleted on the phone but not on the computer,
  or the other way round, connections fail until it is deleted on the other side too (BlueZ refuses to pair
  anew over an existing bond); FerryBeam neither notices nor repairs this.
- **Linux: where pairing is not FerryBeam's to answer.** On a desktop whose own agent is the default one, that
  agent asks the computer's user to confirm the pairing as well, for a member's phone as for anyone's. On a
  system set to be pairable without any agent (`AlwaysPairable` in `/etc/bluetooth/main.conf`), FerryBeam
  registers no agent and such a pairing fails as described in section 8.5.
- **Linux: a pairable flag left over.** FerryBeam takes an adapter that is pairable while its own agent is not
  registered for a sign of another program's agent (section 8.5). Seen on BlueZ 5.85: after bluetoothd was
  restarted while FerryBeam's agent was registered, and when FerryBeam is started again within about 2
  seconds of being stopped, the flag can still be set. FerryBeam then registers no agent (`pairing is left to
  the system's agent`) until the adapter is made not pairable (`bluetoothctl pairable off`) or the computer
  restarts, and a device's first pairing fails meanwhile. Devices already paired are not affected.
- **Linux: pairing while joining.** A phone that is still joining is not a member yet. If the join does not
  finish within the 20 seconds a pairing request waits (and the phone's address was not recognized as a
  member's in the 5 minutes before), the pairing is refused and BlueZ drops the link; a join that has only
  Bluetooth to go on then has to be started again.
- **Linux: the advertising address does not rotate.** BlueZ advertises with the adapter's fixed address
  unless the system is configured for privacy (`Privacy` in `/etc/bluetooth/main.conf`, which needs
  administrator rights and is not something an app may change). Someone nearby can therefore recognize a
  Linux computer that runs FerryBeam by its advertisements over time, and the same holds for any Bluetooth
  use on that computer. The advertisement itself carries only the service UUID.
- **A device that connects can read what the system publishes about itself.** On every platform the
  system's own GATT services sit next to FerryBeam's and answer anyone who connects: the Bluetooth name of
  the device (on Linux the adapter's alias, usually the computer's name) and, on Linux, BlueZ's version.
  FerryBeam may not change either.
- **Linux: tidying BlueZ's connections reaches further than the link.** A device FerryBeam connected to and
  that the user neither paired nor trusted is removed from BlueZ's list when its link ends; removing it also
  removes a block the user had put on that device. A paired device that FerryBeam treats as a member's
  (section 8.4) is disconnected when its last link ends, also when the other device made the connection and
  also after an attempt that failed on a connection that was already there, and BlueZ disconnects the whole
  device: anything else that was using that member's device at that moment (tethering, a phone's own classic
  Bluetooth connection) is cut too. Other paired or trusted devices are not disconnected.
- **Linux: a device known over both kinds of Bluetooth may be reached the wrong way.** BlueZ's
  `Device1.Connect` chooses between LE and classic Bluetooth (BR/EDR) itself for a device it knows over both:
  BlueZ 5.85 uses the kind of the device's last connection, older versions such as 5.64 the kind seen most
  recently within 5 minutes, with classic winning a tie. The only ways to ask for LE (`PreferredBearer`,
  `Adapter1.ConnectDevice`, `org.bluez.Bearer.LE1`) are experimental interfaces that BlueZ hides unless it is
  started in experimental mode. The pairing of section 8.5 gives such a bond (with an iPhone, and with an
  Android phone paired in the system's settings), but FerryBeam does not connect to paired devices (section
  8.5). What is left is a device that is not paired and that BlueZ has also seen over classic Bluetooth at the
  address it advertises FerryBeam's service from: when the connection that comes up is classic, the service
  cannot be reached on it, the attempt fails at once, the connection is dropped and the address is left alone
  for 30 seconds like any failed attempt.
- **Linux: BlueZ and paired devices.** Read in BlueZ's sources (5.85, also 5.64 and 5.72) and seen with a
  bonded Android phone: BlueZ keeps one value per paired device and configuration descriptor, in memory, across
  disconnections; it passes a write to the descriptor on only when the value changes; closing FerryBeam's
  notify socket does not reset it, and nothing asks for the socket again at the next connection. As a client,
  BlueZ's copy of a paired device's services goes wrong when the device changes its services and is not healed
  by reconnecting or restarting BlueZ. A write socket requested for a connection that ends before the answer
  arrives leaves the service's queue of writes stuck: no write from a central without a write socket gets
  through until the service is registered again. Writes that wait for a write socket to be handed out are kept
as pointers into BlueZ's receive buffer (5.64 to 5.85, `pending_write_new`): when a central writes twice
before the socket exists, the socket gets the second write twice, the first copy cut to the first write's
length; FerryBeam's peripheral links therefore send nothing until the first write went through (section 8.4).
The same queue is shared by all centrals: when two centrals write for the first time within that moment, the
second one's write arrives on the first one's socket (rare; the links concerned are not recognized in time and
connect again). BlueZ 5.72 to 5.87 also closes the first subscriber's notify
  socket, whoever it is, when a central that is not paired disconnects. Section 8.5 describes what FerryBeam does
  about it: it does not connect to paired devices and registers its service again. What remains:
  - A paired device that advertises FerryBeam's service but does not connect (it is not looking for members,
    or FerryBeam runs in the background on an iPhone) is not reached from the computer; the link comes when that
    device next scans.
  - A paired central that subscribes again in the moment between its link's end and the service's removal is
    swallowed once more. FerryBeam notices it only through the write socket rule (5 seconds), and only if the
    device writes; FerryBeam's own centrals always write first.
  - A forced registration (a paired central swallowed while other peripheral links exist) happens at most
    every 30 seconds and ends the other peripheral links. A stuck write queue is noticed only after two links
    received nothing, and while other peripheral links exist it lasts until they end.
  - A central that is setting up a link when the service is registered again (connected, services looked up,
    not yet subscribed), or that subscribes during the 250 milliseconds the service is away, fails that attempt
    and tries again later. A paired central is in that position whenever it connects right after another
    paired device's link ended.
  - A paired central that FerryBeam refused while it was banned (for 10 minutes, section 8.5) has its
    next subscription swallowed after the ban as well, until the service is registered again for another
    reason.
  - Every re-registration makes BlueZ send "Service Changed" to paired devices (section 8.5). An iPhone that
    receives it while FerryBeam on it is setting up a link with the computer ends that attempt and tries again
    later.
  - A paired central whose link ended on the computer's side while its connection stayed up (FerryBeam on the
    computer quit or restarted, or its service was registered again by force) and that FerryBeam does not
    disconnect (not known as a member's device in the running app, section 8.4) keeps that link until it ends
    it itself. FerryBeam on an iPhone ends it when it is told "Service Changed"; FerryBeam on Android does not
    (it ignores the notice), so a paired Android phone stays without a working link to the computer until its
    Bluetooth, its app or the connection goes down. The computer cannot reach it meanwhile, since it does not
    connect to paired devices.
  - Two Linux computers that are paired with each other never link over Bluetooth: neither connects to a
    paired device.
- **Linux: each registration of the service uses up handles until bluetoothd restarts.** BlueZ gives a new
  service the handles right after the highest it has given out since it started, and never hands out the
  handles of a removed service again. FerryBeam's service takes 6 (the service; TX's declaration, value and
  configuration descriptor; RX's declaration and value). BlueZ's own services take the first 25 or so, so about
  10,900 registrations fit below the last handle (0xFFFF), fewer if another program registered a service at a
  high fixed handle. After that BlueZ refuses every new GATT service that
  lets BlueZ pick its handles, FerryBeam's and every other program's, until bluetoothd restarts (at the latest
  with the computer): FerryBeam tries again every 5 minutes, and meanwhile no device can link with the computer
  as central, so a paired device, which the computer does not connect to, gets no Bluetooth link at all. The
  rules of section 8.5 register the service again about once per ended link of a paired device; at 50 such links
  a day the handles last about 7 months without a restart of bluetoothd. Someone nearby who keeps connecting and
  leaving without writing (any device, through the rule about links that received nothing), or with a paired
  device, can use them up in about 30 hours (one registration per 10 seconds). Fixed handles would avoid this,
  but are not used: BlueZ does not refuse a service at handles where an identical one already is; it returns
  the existing one, adds the new characteristics to it, and on the failure that follows removes the old
  application's service while that application still refers to it, which can crash bluetoothd later; BlueZ
  5.64 and 5.72 lay out a fixed set of handles correctly only if they insert the characteristics in one
  particular order, which is not defined; and a high fixed handle moves the point from which BlueZ gives out
  handles for every other program.
- **Linux: a bonded iPhone depends on where BlueZ puts its own services.** iOS keeps a copy of a bonded
  peripheral's attribute table and uses it without discovering the services again; it refreshes the copy only
  when it receives a "Service Changed" indication from the handle its copy has for that characteristic. BlueZ
  5.85 builds its own part of the table when bluetoothd registers the adapter (`populate_gap_service` in
  `src/gatt-database.c`): the GAP service gets the Central Address Resolution characteristic (0x2AA6) only if
  the kernel reports the LL-privacy setting at that moment, which it does when LE is already switched on in the
  kernel. So GAP takes 5 handles when bluetoothd first meets the adapter after the computer starts (or after the
  adapter was added again), and 7 when bluetoothd is restarted while the adapter stays (a package update,
  `systemctl restart bluetooth`, a crash). Every handle after GAP, Service Changed's included, moves by 2. A
  phone bonded under one layout then connects, encrypts, writes its subscriptions to handles that are something
  else now (refused), does not recognize the Service Changed indication, and hangs up, at every connection:
  until the computer restarts, which brings back the layout it bonded under, or, if it bonded while the
  7-handle layout was up, until bluetoothd is restarted again or the pairing is removed on both sides and made
  again. FerryBeam sees none of these connections and cannot repair this. BlueZ 5.64 and 5.72 always include the
  characteristic, so their layout does not change this way, but a system upgrade across that change in BlueZ
  moves the table once. Seen with an iPhone and BlueZ 5.85: bringing back the 5-handle layout without
  restarting the computer (`systemctl stop bluetooth; btmgmt power off; btmgmt le off; systemctl start
  bluetooth`) made the phone's old copy work again at its next connection.
- **Linux: an address recognized as a member's may pair.** A Bluetooth address can be forged. The agent lets a
  pairing through for an address as long as a member's link with that address is up and for 5 minutes after it
  was last seen (section 8.5). Someone within radio range who connects from that address in that time and
  starts a pairing gets a bond with the computer. A phone changes its random address about every 15 minutes,
  which limits the window; devices whose address does not change (Linux computers, Windows PCs, some Android
  phones) give a copied address a new window whenever they link with the computer again. On a desktop a bond can
  mean more than Bluetooth for FerryBeam: BlueZ may, for example, accept a bonded device as a keyboard, which
  could then type on the computer. FerryBeam itself gives such a device nothing; its links are still recognized
  by key. A device removed from the circle still passes during the same window. A forger can also use a member's
  address to keep that member's Bluetooth path down: a pairing request the agent refuses keeps FerryBeam from
  connecting to that address for 30 seconds, and a pairing the agent accepted that then fails on its own (the
  forger lets it run out or aborts it) bans the address in both directions for 10 minutes, for the real device
  as well.
- **Linux: a relay can get a bond.** Recognition proves who is at the far end of the bytes, not who holds the
  radio connection; section 4.1 already notes that a relay without keys can become the Bluetooth path between
  two devices. A device that relays between the computer and a member's device has its own address recognized
  as a member's and can therefore get a bond through the agent (with what a bond can mean, as above). It needs
  relay equipment and a member's device within its reach.
- **Linux: some classic Bluetooth pairings never reach the agent.** While FerryBeam's agent is the default one,
  the adapter is bondable. For classic Bluetooth (BR/EDR) the kernel itself accepts a pairing when this computer
  starts the authentication (because a classic channel that needs security is being opened, in either
  direction) and the other device claims to have no input or output, whatever the agent's capability; the bond
  is stored by BlueZ and FerryBeam's agent never sees the request. This needs a classic connection with that
  device, which comes about in one of two ways. Either the computer accepts classic connections from unknown
  devices: the kernel accepts them only while the adapter is connectable (or from addresses on its list of
  bonded devices allowed to reconnect, which already have a key, so a new pairing with them reaches the agent).
  BlueZ 5.85, and 5.64 the same, turns connectable off when it starts and on only while the computer is set
  discoverable (for example by `bluetoothctl discoverable on`; a desktop's Bluetooth settings that make the
  computer visible usually register their own agent as the default one meanwhile); on very old kernels without
  kernel-side connection control, BlueZ keeps the adapter connectable all the time. A device that connects can
  then open, for example, the classic HID channel, which BlueZ listens on by default and protects. Or FerryBeam's own
  `Device1.Connect` ends up on the classic bearer with such a device: one that advertises FerryBeam's service
  over LE and that BlueZ also knows over classic Bluetooth (see "reached the wrong way" above), when BlueZ then
  connects one of the device's classic profiles that needs security. A pairing the other device starts itself
  always reaches the agent, and every LE pairing does too (section 8.5). Found by reading the kernel's and
  BlueZ's sources; not tried on a device.
- **Linux: one pairing request at a time.** BlueZ gives an agent one request at a time, and a stranger's
  request is held for up to 20 seconds before it is refused (section 8.5). Repeated requests from a stranger
  can therefore delay a member's first pairing or keep it from being answered before the phone's request runs
  out. The same 20 seconds' wait applies to any pairing that has nothing to do with FerryBeam and falls to the
  default agent while FerryBeam's is the default one.
- **A nearby device can waste a little of this one's effort.** It can advertise with another device's
  address so that FerryBeam connects in vain (on Linux the failed attempt removes BlueZ's record of an
  unpaired device with that address), connect without ever subscribing and hold a connection, or subscribe
  and unsubscribe over and over, each time costing a handshake and two log lines. None of it gets a link
  recognized.
- **A connectable device can be asked to pair.** FerryBeam's own service never asks for pairing, but anyone
  who connects, or whom FerryBeam connects to, can start the system's pairing, which may show the system's
  pairing prompt. Accepting it pairs the computer or phone with a stranger's device; FerryBeam gives such a
  device nothing. On Linux, FerryBeam's agent refuses such a pairing unless the device is a member or uses an
  address recognized as a member's (section 8.5); while that agent is the default one the adapter is
  bondable, so a stranger's attempt gets as far as being refused by the agent instead of by the adapter, or,
  for the classic pairings above that the kernel accepts by itself, is not refused at all.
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
