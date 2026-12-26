# Wire protocol

This is the byte-level reference for FerryBeam's device-to-device protocols: the QUIC application protocols (pairing,
sync, transfer), their framing and messages, the signed objects they carry, the pairing ticket, and the sealed mailbox
envelope. It is for anyone writing a compatible tool or a protocol test. Every value here is taken from
`crates/ferrybeam-core/src` (`wire.rs`, `proto.rs`, `pair.rs`, `sync.rs`, `xfer.rs`, `envelope.rs`, `ticket.rs`,
`net.rs`, `roster.rs`, `msg.rs`); when in doubt, the code wins. The HTTP API of the server is in
[server-api.md](../reference/server-api.md).

## Transport

Devices talk over QUIC connections made with iroh 1.7. A device's iroh endpoint ID is its **device ID**: the 32-byte
Ed25519 public key. The TLS handshake authenticates both ends by these keys, so `Connection::remote_id()` is the
peer's device ID and no further authentication happens inside the protocols. The same connections run over direct
IP paths, relays and Bluetooth LE ([bluetooth.md](bluetooth.md)); the protocols do not see the difference.

Each protocol has its own ALPN, which carries its version:

| Constant | ALPN | Purpose | Connections |
|---|---|---|---|
| `ALPN_PAIR` | `ferrybeam/pair/6` | Pairing with a ticket | One per pairing attempt, dialed by the device that uses the ticket |
| `ALPN_SYNC` | `ferrybeam/sync/5` | Roster exchange, messages, acknowledgements, liveness | One long-lived session per pair of members |
| `ALPN_XFER` | `ferrybeam/xfer/3` | File bytes | Opened on demand by the downloading device, closed after 30 s idle |

There is no version negotiation: an incompatible change gets a new ALPN, and devices with different versions do not
connect.

### Framing

Control messages are Protobuf (proto3 encoding, declared with `prost` in `proto.rs`) sent as length-prefixed frames
on bidirectional streams:

```text
frame = length (u32, big endian) || length bytes of one encoded message
```

A stream that ends cleanly before a frame header means "no more frames". The reader checks `length` against a limit
before allocating and grows its buffer only as bytes arrive. Limits:

| Limit | Bytes | Where |
|---|---|---|
| `MAX_PAIR_REQUEST_FRAME` | 4 KiB | First pairing frame (before the secret is checked) and `PairDone` |
| `MAX_PAIR_FRAME` | 256 KiB | Other pairing frames (rosters) |
| `MAX_HELLO_FRAME` | 192 KiB | The `Hello` frames of a sync handshake |
| `MAX_SYNC_FRAME` | 8 MiB | Sync frames after the handshake |
| `MAX_XFER_FRAME` | 4 KiB | Transfer control frames |
| data frame | 1 MiB | Raw file data frames (see [Transfer](#transfer-ferrybeamxfer3)) |

Field numbers are part of the contract. Retired field numbers are never reused. Unknown fields are ignored, and a
`oneof` variant a receiver does not know decodes as empty and is ignored (sync frames) or kept as an unknown message
(message bodies).

### Close codes

QUIC application close codes (`wire.rs`):

| Code | Name | Meaning |
|---|---|---|
| 0 | `CLOSE_OK` | Normal shutdown |
| 1 | `CLOSE_NOT_MEMBER` | The remote is not a member (removed, or not known) |
| 2 | `CLOSE_DUPLICATE` | A newer or preferred connection to the same peer replaced this one |
| 3 | `CLOSE_PROTOCOL` | Protocol violation, or a failed pairing |
| 4 | `CLOSE_REMOVED` | The remote was removed from the circle |
| 7 | `CLOSE_UNRESPONSIVE` | The remote did not answer a liveness check in time |

## Common values

- **Device ID**: 32 raw bytes in Protobuf `bytes` fields; 64 lowercase hex characters in text.
- **Stamp**: a hybrid logical clock value, `u64` = Unix milliseconds `<< 16` | a 16-bit counter. Stamps of one device
  strictly increase. A message is identified by `(author, stamp)`.
- **Platform**: one of `windows`, `android`, `linux`, `macos`, `ios`, `web` (a device in a browser), `cli`; unknown
  names are read as `cli`, so a build that predates a platform shows it as `cli`.

## Signed objects

### Roster records and profiles

A roster is a set of signed records; [membership.md](membership.md) describes how they are merged and what they mean.
On the wire:

```protobuf
message RosterRecord {   // writer says: subject is present or removed
  bytes  subject   = 1;  // 32 bytes
  uint32 status    = 2;  // 1 = present, 2 = removed
  uint64 stamp     = 3;  // writer's clock
  bytes  writer    = 4;  // 32 bytes
  bytes  signature = 5;  // 64 bytes, Ed25519 by writer
}
message RosterProfile {  // what a device says about itself
  bytes  subject   = 1;  // 32 bytes, also the signer
  string name      = 2;  // at most 128 bytes
  string platform  = 3;  // at most 32 bytes
  string relay_url = 4;  // empty = none; at most 512 bytes
  uint64 stamp     = 5;
  bytes  signature = 6;  // 64 bytes, Ed25519 by subject
}
message RosterHello {    // a whole roster, or some rows of one
  repeated RosterRecord  records  = 1;
  repeated RosterProfile profiles = 2;
}
```

Signing inputs (`‖` is concatenation, integers big endian):

```text
record:  "ferrybeam/roster-record/1\0" ‖ subject(32) ‖ status(1 byte) ‖ stamp(u64) ‖ writer(32)
profile: "ferrybeam/roster-profile/1\0" ‖ subject(32) ‖ stamp(u64)
         ‖ len(name, u32) ‖ name ‖ len(platform, u32) ‖ platform ‖ len(relay_url, u32) ‖ relay_url
```

Malformed rows are dropped individually. Records stamped more than 24 hours ahead of the receiver's clock are ignored.

### Messages

A message is a text, a file entry or a retraction, sent by its author to the devices it names
([messaging.md](messaging.md)).

```protobuf
message MsgPayload {
  // field 1 retired
  bytes          author     = 2;   // 32 bytes
  uint64         stamp      = 3;   // author's clock; nonzero, fits in i64
  repeated bytes recipients = 4;   // 1..64 device IDs, strictly ascending, never the author
  bool           to_all     = 5;   // the author chose "all devices" (display only)
  oneof body {
    TextBody    text    = 10;
    FileBody    file    = 11;
    RetractBody retract = 12;
  }
}
message TextBody    { string text = 1; }  // 1 byte .. 1 MiB
message FileBody {
  string name     = 1;  // 1..1024 bytes
  uint64 size     = 2;  // fits in i64
  string mime     = 3;  // at most 255 bytes
  bytes  batch_id = 4;  // empty = none; at most 32 bytes
  string rel_path = 5;  // empty = none; "/"-separated, includes the name; at most 4096 bytes
  bytes  blake3   = 6;  // 32 bytes: BLAKE3 of the file content
}
message RetractBody {
  bytes  target_author = 1;  // 32 bytes
  uint64 target_stamp  = 2;  // nonzero
}
message SignedMsg {
  bytes payload   = 1;  // encoded MsgPayload, exactly as signed
  bytes signature = 2;  // Ed25519 by author over "ferrybeam/msg/1\0" ‖ payload
}
```

The signature covers the encoded payload bytes; every party stores and forwards those same bytes. A signed payload is
at most 1.25 MiB for a text and 64 KiB for anything else. A body that breaks a limit makes the message invalid; a
message without a body (a kind the receiver does not know) is stored and acknowledged but has no effect.

## Pairing ticket

Text form:

```text
ferrybeam:pair:<base64url without padding of an encoded PairTicket>
```

```protobuf
message PairTicket {
  bytes           host          = 1;  // 32 bytes: the device that made the ticket
  string          relay_url     = 2;  // empty = none
  repeated string direct_addrs  = 3;  // "192.168.1.5:4433", "[fe80::1]:4433"; at most 8
  bytes           secret        = 4;  // 16 random bytes, single use
  uint64          expires_at_ms = 5;  // Unix milliseconds
}
```

Readers accept at most 2048 characters, ignore surrounding whitespace and trailing `=`, require a valid Ed25519 `host`
and a 16-byte secret, and skip addresses they cannot parse. Writers list private IPv4 addresses first, then other
IPv4, then IPv6, and put the secret and expiry last, so that hiding the last 48 characters of the text hides the
secret. Whether a ticket has expired is decided by the host's clock; a joining device refuses on its own only tickets
more than 10 minutes past their expiry by its clock.

## Pairing (`ferrybeam/pair/6`)

The device that uses the ticket (the **joiner**) dials the ticket's `host` with `ALPN_PAIR` and checks that the
connected `remote_id` equals `host`. Everything runs on one bidirectional stream opened by the joiner.

```mermaid
sequenceDiagram
  participant J as Joiner
  participant H as Host (showed the code)
  J->>H: PairRequest { secret }
  J->>H: RosterHello (joiner's whole roster)
  Note over H: check secret; ask the user if required
  H->>J: PairResponse { Accepted, roster, e1 }
  Note over J: verify e1, merge, write e2, store (paired)
  J->>H: PairDone { e2 }
  Note over H: verify e2, store (paired)
```

```protobuf
message PairRequest  { bytes secret = 1; }
message PairResponse {
  PairStatus   status = 1;
  RosterHello  roster = 2;  // with Accepted: the host's roster with the joiner's merged in
  RosterRecord e1     = 3;  // with Accepted: "joiner is present", written by the host
}
message PairDone     { RosterRecord e2 = 1; }  // "host is present", written by the joiner
enum PairStatus {
  UNSPECIFIED = 0; ACCEPTED = 1;
  REJECTED = 2;    // the host's user declined
  REFUSED = 3;     // wrong secret, used or voided ticket, or too many waiting requests
  EXPIRED = 4;
  TIMEOUT = 5;     // the host's user did not answer in time
  BUSY = 9;        // the host is in another pairing; the ticket stays valid
}
```

Host side:

1. Accept the stream and read `PairRequest` (at most 4 KiB) within 10 s (15 s over Bluetooth).
2. Check the secret in constant time against the live tickets. On a miss, wait 500 ms and answer `Refused`; on an
   expired ticket answer `Expired`; if the host is already in a pairing, wait 500 ms, keep the ticket usable and answer
   `Busy`. A matching ticket is consumed.
3. Read the joiner's `RosterHello` (at most 256 KiB, same deadline).
4. If the ticket is a text code and the host already has other members, ask the user (up to 120 s): `Rejected` or
   `Timeout` otherwise.
5. Merge the joiner's roster into a copy of its own, write `e1`, send `PairResponse { Accepted, roster, e1 }` and
   finish its side of the stream.
6. Read `PairDone` (at most 4 KiB) within 10 s. Only if `e2` is valid (`subject` = host, `writer` = joiner, present,
   signature verifies) does the host store the merged roster and `e2`. Otherwise nothing changes on the host; if the
   joiner did complete, the host takes it in when the joiner later connects and shows `e1`.

Non-accepting answers are a `PairResponse` with only `status`, after which the host finishes the stream and closes.

Joiner side: open the stream and write both frames within 10 s; wait for the answer up to 140 s, giving up earlier if
the host goes silent for 12 s; on `Accepted`, check that `e1` names the joiner as `subject`, the host as `writer`, is
present and verifies; merge, write `e2` and store (the joiner is now paired); send `PairDone`, finish the stream and
wait up to 10 s for it to be acknowledged. The joiner closes with `CLOSE_OK` on success and `CLOSE_PROTOCOL`
otherwise.

A host serves at most 16 pairing connections at once and 2 per remote device. See [security.md](security.md#pairing)
for the guessing limits.

## Sync (`ferrybeam/sync/5`)

One bidirectional stream per connection, opened by the dialer. Every frame is a `SyncFrame`:

```protobuf
message SyncFrame {
  oneof kind {
    SyncHello   hello    = 1;
    RosterHello roster   = 2;  // the sender's roster changed: all of it
    SyncPing    ping     = 3;
    SyncPing    pong     = 4;  // echoes the ping
    SyncMsgs    msgs     = 5;
    SyncMsgAcks msg_acks = 6;
    WifiLink    wifi_link = 7; // agreeing on a Wi-Fi link
  }
}
message SyncHello   { RosterHello roster = 1; bytes instance = 2; }
message SyncPing    { uint64 nonce = 1; }
message SyncMsgs    { repeated SignedMsg msgs = 1; }
message SyncMsgAcks { repeated MsgAck acks = 1; }
message MsgAck {
  bytes       author = 1;  // author of the message (32 bytes)
  uint64      stamp  = 2;
  MsgAckState state  = 3;
}
enum MsgAckState {
  UNSPECIFIED = 0;
  RECEIVED = 1;   // stored (or deleted here before, or a duplicate)
  FILE_DONE = 2;  // the message's file is complete and verified here
  REFUSED = 3;    // not accepted
}
message WifiLink {
  oneof kind {
    WifiLinkWant  want  = 1;
    WifiLinkOffer offer = 2;
    WifiLinkReady ready = 3;
    WifiLinkEnd   end   = 4;
  }
}
message WifiLinkWant  {}
message WifiLinkOffer {
  string ssid       = 1;
  string passphrase = 2;
}
message WifiLinkReady { bytes addr = 1; uint32 port = 2; }  // IPv6 address (16 bytes) and UDP port the host dials
message WifiLinkEnd   {}
```

`instance` is 16 random bytes chosen each time a node starts; a different value on a new connection means the peer
restarted.

### Handshake

1. The dialer sends `Hello { its whole roster, instance }`.
2. The acceptor reads it (at most 192 KiB, within 15 s), merges the roster, then looks at what its roster says about
   the dialer:
   - a member: it answers with its own `Hello` and the session starts;
   - known but removed: it answers with its `Hello` (so the dialer learns it is out), finishes the stream and closes
     with `CLOSE_NOT_MEMBER`;
   - unknown: it closes with `CLOSE_NOT_MEMBER` without answering. (A device that is itself out of its circle answers
     everyone with its `Hello`, which carries its own removal record.)
3. The dialer reads the answer (same limits), merges it, and continues only if the acceptor is a member by its own
   roster; otherwise it closes with `CLOSE_NOT_MEMBER`.

### Session

After the handshake each side, independently:

- sends its whole roster as `Roster` if it changed since its `Hello`, and again whenever it changes;
- sends `Msgs` with every message it authored for the peer that the peer has not confirmed, then new ones as they are
  written. Frames hold at most 1024 messages (the sender aims at about 4 MiB per frame). Membership and whether each
  message is still owed are checked again right before each frame;
- sends `MsgAcks` with `FILE_DONE` for files of the peer's messages that completed here and were not yet reported.

The receiver of `Msgs` verifies and stores each message, then answers with `MsgAcks` (at most 4096 per frame):
`RECEIVED` or `REFUSED`, or nothing when the author is not yet known here (the author tries again on a later
connection). Messages are never forwarded: a message received on a session must have the peer as its author.

`WifiLink` frames set up and end a temporary Wi-Fi network between the two devices; which device sends which, and when,
is in [wifi-link.md](wifi-link.md#4-setting-a-link-up). A device that cannot take part ignores them, except that an
`Offer` it did not ask for is answered with `End`, and so is a `Want` while the host has another link.

A `Roster` that makes either side a non-member ends the session with `CLOSE_NOT_MEMBER`. A `Msgs` frame with more
than 1024 messages or a `MsgAcks` frame with more than 4096 answers ends it with `CLOSE_PROTOCOL`. A second `Hello`
and unknown frame kinds are ignored.

**Liveness**: either side may send `Ping { random nonce }`; the other answers `Pong` with the same value. Any frame
received counts as a sign of life. A side that hears nothing within four round trips of the current path (2 s to 15 s)
closes the connection with `CLOSE_UNRESPONSIVE`. See [connectivity.md](connectivity.md#presence-and-connection-states).

### Duplicate sessions

Both members dial each other, so two sessions between the same pair can exist. When a new session is registered while
another is open:

1. If both carry an `instance` and the values differ, the peer restarted: the new session wins, and transfer
   connections from before the restart are closed too.
2. Otherwise both sides keep the session dialed by the smaller device ID (byte-wise). Between two sessions with the
   same dialer, the newer wins.
3. Before a new session is turned away in favour of the existing one, the existing one must answer a ping; if it does
   not, the new one replaces it.

The losing connection is closed with `CLOSE_DUPLICATE`.

## Transfer (`ferrybeam/xfer/3`)

The receiver pulls. It opens a transfer connection to a device that may hold the file (the author first, then other
recipients that completed it) and, for each file, one bidirectional stream. The serving device accepts transfer
connections from current members only, and at most 16 streams at a time per connection.

On a [Wi-Fi link](wifi-link.md#3-how-the-core-uses-a-link) there is one transfer connection, dialed by the host, and both
devices open their streams on it; everything else is the same.

```protobuf
message XferRequest {
  bytes      author   = 1;  // author of the file message
  uint64     seq      = 2;  // stamp of the file message
  uint64     offset   = 3;  // bytes the receiver already has
  XferPolicy policy   = 4;  // the receiver's rule for slow links
  bool       relay_ok = 5;  // the receiver agrees to this file over the relay
  bool       bt_ok    = 6;  // the receiver agrees to this file over Bluetooth
}
enum XferPolicy { DEFAULT = 0; DIRECT_ONLY = 1; NO_RELAY = 2; }
enum XferPath   { UNKNOWN = 0; DIRECT = 1; RELAY = 2; BLUETOOTH = 3; }
enum XferStatus {
  UNSPECIFIED = 0; OK = 1;
  NOT_FOUND = 2;           // not held here, or the requester is not a recipient
  SOURCE_UNAVAILABLE = 3;  // the source file was modified or removed
  BAD_OFFSET = 4;          // offset beyond the end of the file
  BUSY = 5;                // too many transfers at once
  WAIT_DIRECT = 6;         // the sender's path is a slow link the rules do not allow
  NEED_CONFIRM = 7;        // the sender's path is a slow link and the receiver has not agreed
}
message XferHeader  { XferStatus status = 1; uint64 size = 2; XferPath path = 3; }
message XferTrailer { bytes blake3 = 1; XferStatus status = 2; XferPath path = 3; }
```

Exchange on one stream:

1. The receiver writes `XferRequest` (control frame) and finishes its side.
2. The sender reads it within 15 s and answers with `XferHeader`. Any status other than `OK` ends the stream. `NOT_FOUND`
   is the answer whenever the requester is not a recipient, so a non-recipient cannot tell whether the message exists.
   `WAIT_DIRECT` and `NEED_CONFIRM` carry the slow link the sender is on in `path`.
3. With `OK` (`size` = the whole file, `path` = the sender's current path), the sender streams the bytes from `offset`
   as raw data frames, not Protobuf:

   ```text
   data frame = tag (u8: 1 direct, 2 relay, 3 bluetooth) || length (u32, big endian) || length bytes
   end        = a single 0 byte
   ```

   Chunks are 256 KiB; receivers accept 1 byte to 1 MiB and never more than what remains. The tag names the path the
   chunk left on; unknown tags count as the relay.
4. After the end byte the sender writes `XferTrailer`: `{ blake3 of the whole file, OK }` when everything was sent,
   or `{ empty, WAIT_DIRECT | NEED_CONFIRM, path }` when it stopped because the rules no longer allowed the path.

The sender re-checks the rules before every chunk against its own current path, combining its own settings with the
receiver's `policy`, `relay_ok` and `bt_ok` (unknown `policy` values count as `DIRECT_ONLY`). Before answering with a
hold it waits up to 2 s for the path to become direct. The rules are described in
[connectivity.md](connectivity.md#slow-links-and-file-rules).

If the file changes on disk or its message is deleted while it is being sent, the sender resets the stream with code
`1`. The receiver writes into `<name>.fbpart`; after any interruption it asks again with `offset` = the length of the
partial file (`BAD_OFFSET` makes it start over), and after a hold it asks again every 1.5 s or as soon as its path or
settings change. A `header.size` that differs from the size in the signed entry counts as `SOURCE_UNAVAILABLE`. A
completed file is
accepted only if the BLAKE3 hash of all of its bytes equals the `blake3` in the signed file entry; only then is it
renamed to its final name and `FILE_DONE` reported to the author.

Timeouts: 30 s for the header, 60 s for the trailer after the last data byte.

## Mailbox envelope

Messages and roster rows for a device that is offline go into its server mailbox as a sealed envelope (format
version 4, `envelope.rs`):

```text
envelope = 0x04 || ephemeral X25519 public key (32) || ChaCha20-Poly1305 ciphertext || tag (16)
```

- The plaintext is an encoded `Parcel`:

  ```protobuf
  message Parcel {
    // field 1 retired
    repeated SignedMsg msgs   = 2;  // at most 1024
    RosterHello        roster = 3;  // the sender's roster, or rows of it
  }
  ```

  A parcel holds at least one message or a roster.
- The recipient's X25519 public key is its Ed25519 device key mapped from Edwards to Montgomery form. The recipient's
  X25519 secret is the Ed25519 secret scalar (the lower half of SHA-512 of the seed; X25519 clamps it); `Node`
  exposes it as the envelope opening key for the iOS notification service extension.
- `shared = X25519(ephemeral secret, recipient public)`; an all-zero result is rejected.
- `key = BLAKE3 derive_key("ferrybeam envelope v4 key", shared ‖ ephemeral public ‖ recipient Ed25519 public)`.
- Nonce: 12 zero bytes (every envelope has a fresh ephemeral key).
- Associated data: `"ferrybeam envelope v4" ‖ recipient Ed25519 public`.
- At most 16 KiB in total (`MAX_ENVELOPE_BYTES`), lowered to the server's `max_envelope_bytes` if that is smaller.

Opening checks the envelope as a whole (version, size, decryption, form). The messages and records inside are then
verified one by one by their own signatures, and one that fails is dropped alone; the sender reported by the server is
not relied on. A roster that does not fit is sent without its profiles. The fixture
`crates/ferrybeam-core/tests/data/envelope-v4.json` pins the format for second implementations.

A push for a mailbox delivery has the JSON payload `{"t": "mail" | "wake", "from": "<sender hex>", "p": "<envelope
base64>"}`; `p` is present only for `mail` and only when its base64 text is at most 3000 characters. Details are in
[server-api.md](../reference/server-api.md#push-and-wake).
