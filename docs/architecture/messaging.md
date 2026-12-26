# Messaging

This document describes how texts and file entries travel between devices: the message format and IDs, who a
message goes to, the rules a device applies before it accepts one, how delivery works (direct connection,
server mailbox, wake-up push) and how its state is tracked, expiry and cancellation, deleting and "delete
everywhere", and how messages are stored. It is for contributors working on the core library and for reviewers.
Method signatures and JSON shapes are in [core-api.md](../reference/core-api.md); the file bytes themselves are
covered in [file-transfer.md](file-transfer.md); who counts as a member is defined in
[membership.md](membership.md).

## Model in brief

- A **message** is a text, a file entry (metadata only), or a retraction. Its author signs it and names its
  **recipients**: one or more other members of the circle.
- A message travels **only between its author and its recipients**: over a direct connection between the two,
  or through the recipient's mailbox on the server. No third device ever passes a message on, and messages are
  not part of any replicated log.
- Every device involved holds the same signed bytes, so every recipient knows who else the message went to.
- Each device therefore holds only what it sent and what was sent to it. A device that joins later does not see
  earlier messages.
- The author tracks a **delivery** state per recipient: waiting, sent, delivered, and a few end states.

Code: `msg.rs` (format, signing, limits), `store_msgs.rs` (receiving rules, deliveries, deletion, queries),
`sync.rs` (direct delivery), `server_link.rs` and `envelope.rs` (mailbox and wake-up), `node.rs` (the `Node`
methods).

## Terms

| Term | Meaning |
|---|---|
| **Timeline item** | A text or file message as shown to the user (`TimelineItem`). Retractions are messages but not timeline items. |
| **Recipients** | The devices a message names: 1 to 64, sorted, no duplicates, never the author. |
| **Parties** | The author plus the recipients of a message. |
| **Delivery** | Getting one message to one recipient. The author keeps one delivery state per message and recipient. |
| **Mailbox** | A per-device store on the FerryBeam server that holds encrypted envelopes until the device fetches them. It holds text only, never file bytes. |
| **Wake** | A push notification, sent by the server on request, that makes a sleeping device (usually a phone) come online. |
| **Conversation** | A view of the timeline: the messages with one device, or the "all devices" messages. The core offers it as a query scope; it stores no conversation objects. |

## Message format

```text
SignedMsg  { payload: bytes, signature: 64 bytes }
signature = Ed25519(author key, "ferrybeam/msg/1\0" || payload)

MsgPayload {
  author      32 bytes
  stamp       u64            the author's hybrid logical clock at sending
  recipients  1..64 x 32 bytes, ascending, no duplicates, not the author
  to_all      bool           the author chose "all devices" (display only)
  body        one of:
    Text    { text }                                       up to 1 MiB
    File    { name, size, mime, batch_id, rel_path, blake3 }
    Retract { target_author, target_stamp }
}
```

- The signed `payload` bytes are stored and forwarded exactly as received.
- Limits (`msg.rs`): text 1 MiB; a text message's payload 1.25 MiB; any other payload 64 KiB; file name 1024
  bytes; relative path 4096 bytes; MIME type 255 bytes; batch ID 32 bytes; 64 recipients.
- A file entry carries the BLAKE3 hash of the whole content, so whichever device serves the bytes, the receiver
  can verify them against what the author signed.
- A body of a kind this version does not know is acknowledged but not stored and has no effect. A body that
  breaks a limit makes the whole message invalid.

Envelope and frame layouts are in [protocol.md](protocol.md).

## IDs and ordering

A message is identified by `ItemId { author, seq }`, where `seq` is the message's stamp. The text form is
`<author hex>:<stamp>`; the stamp has about 18 decimal digits. The ID is the same on every party, so a recipient
can look a message up by the ID the sender reports.

The stamp comes from the author's hybrid logical clock (upper 48 bits Unix milliseconds, lower 16 bits a
counter), persisted in the database and strictly increasing, so `(author, stamp)` is unique. Each file of a
multi-file send gets its own stamp. When a device receives a message, its own clock moves forward to the
message's stamp (unless that stamp is more than ten minutes ahead of its wall clock), so a reply always sorts
after what it answers.

The timeline is ordered by `(stamp, author)`, newest first in queries. Every party sees the same order. A
message that arrives late (it was written while the devices were apart) is placed by the time it was written,
not at the bottom.

## Sending

`send_text`, `send_files` and `send_files_moving` take a `SendTo`:

- `SendTo::All` expands, at the moment of sending, to every other current member, and sets `to_all`. Devices
  that join later do not get the message.
- `SendTo::Devices(list)` sends to the devices named; this device is ignored, duplicates are removed, and every
  device must be another current member.

Errors: `no_recipients` (nobody else to send to, for example before the first pairing), `not_member` (a named
device is not another member), `too_large` (more than 64 recipients, or text over 1 MiB), `invalid_argument`
(empty text).

The messages and one `waiting` delivery per recipient are written in one database transaction. Then the node
emits `TimelineChanged`, sends the messages on any open sessions with recipients, and queues them for the
mailboxes of the others.

## Receiving rules

A message is checked in this order, whether it came over a direct connection or from the mailbox:

1. **Form and signature.** It decodes, respects the limits, its recipients are well formed, and the signature
   is the author's. Otherwise it is refused.
2. **Final refusals.** The message is refused if the author is this device, this device is not among the
   recipients, it came over a direct connection from a device other than its author (nothing is accepted
   second-hand), or the author is **removed** in this device's roster.
3. **Not yet.** If the author is not a member but not removed either (this device has not heard of it yet,
   for example a member added moments ago), nothing is stored and nothing is answered. The author keeps the
   message and offers it again on a later connection.
4. **Deleted before.** If `(author, stamp)` is in this device's record of deleted messages, it is not stored and
   is answered "received".
5. **Duplicate.** If the same ID is already held with the same bytes, it is answered "received". The same ID
   with different bytes is ignored, logged, and answered "refused".
6. **Takes effect.** A text or file entry is stored and appears in the timeline (`TimelineChanged`). A file
   entry is downloaded at once if its size is within this device's automatic download limit (see
   [file-transfer.md](file-transfer.md#automatic-download)). A retraction is handled as described in
   [Deleting](#deleting).

Recipients that this device does not know, or knows as removed, do not affect acceptance: devices may learn of
roster changes at different times. Those devices matter only when a file is to be fetched.

## Delivery

### States

The author tracks each delivery through internal stages and shows the user a simpler state
(`DeliveryState`). Texts and files use the same user-visible states; a file counts as delivered only once the
recipient has all of it.

| Stage (stored) | Shown as | Meaning |
|---|---|---|
| `waiting` | `waiting` | Not handed to anyone yet ("waiting for the device to come online"). |
| `mailed` | `sent` | In the recipient's server mailbox; the recipient has not confirmed it. |
| `received` | text: `delivered`; file: `sent` | The recipient confirmed the message. For a file, it knows of the file but does not have all of it yet. |
| `done` | `delivered` | Files only: the recipient has the whole file, verified. |
| `expired` | `expired` | Could not be handed over for 30 days; no longer tried ("not delivered"). |
| `cancelled` | `cancelled` | The recipient is no longer a member. |
| `refused` | `refused` | The recipient refused it. This indicates a defect or a device not following the rules. |

States only move forward: `waiting -> mailed -> received -> done`. `waiting` may become `expired`;
`waiting` and `mailed` may become `cancelled` or `refused`. A delivery that reached `received` is never
cancelled. `mailed` never expires: the recipient has probably fetched it already, and it is only confirmed once
the two devices are connected at the same time.

"Delivered" is therefore always confirmed by the recipient device itself; a message that has only passed
through the mailbox stays "sent" until the next direct connection between the two.

Every state change emits `TimelineChanged` for that item. `wait_delivered(items, timeout)` waits until no
delivery of the given messages is `waiting` any more (each is confirmed or in a mailbox); the command line uses
it for one-shot sends.

### Direct connection

Every pair of members keeps a long-lived session (see [connectivity.md](connectivity.md)). After the roster
exchange at its start (see [membership.md](membership.md#at-the-start-of-every-connection)):

1. Each side gives up deliveries that have expired, then sends the other every message it wrote for it that is
   still `waiting` or `mailed`, oldest first, in `Msgs` frames (at most 1024 messages and about 4 MiB per frame).
   It also sends the "file complete" notices it still owes the other as author (see below).
2. While the session is up, new messages for that peer go out at once.
3. The receiver applies the receiving rules and answers in `MsgAcks` frames **after** storing: `received`,
   `refused`, or `file_done`. Duplicates are answered too.
4. On `received` the delivery moves to `received`; on `refused` to `refused`. Without an answer (the connection
   ended) the delivery stays where it was and the message is sent again on the next connection. There is no
   resend timer within a session.

Before each frame, the sender checks again that the peer is still a member and that each message is still
owed. If nothing at all comes back from the peer within four seconds of sending, the session is asked to prove
it is alive (see [connectivity.md](connectivity.md)).

**File complete.** When a recipient has downloaded and verified a whole file (from any device that served it),
it tells the author with a `file_done` answer: at once if connected, otherwise on the next session with the
author. The author's delivery moves to `done`. When the author itself served the whole file to a recipient, it
records `done` without waiting for the notice.

### Server mailbox

The mailbox is used when a server is in use (the official server by default, or one set under "Advanced
settings") and the relay policy is not `Offline`. The HTTP API is in
[server-api.md](../reference/server-api.md).

**Sending.**

- A new message that fits into an envelope (16 KiB by default, lowered if the server answers `too_large`) is
  queued for the mailboxes of its recipients, including ones that are connected right now: if that connection
  ends before the recipient confirms, the mailbox takes over.
- About 300 ms after the first queued item, the queue is flushed: for each recipient that is **not connected**,
  its waiting messages (and the roster, when it is due; see [membership.md](membership.md#through-the-mailbox))
  are packed into as few envelopes as possible, each encrypted for that recipient, and posted. Connected
  recipients are skipped; they get everything over the session.
- A posted message becomes `mailed`.
- A message too large for an envelope never goes into the mailbox. It waits for a direct connection, and the
  recipient is woken if it is offline.
- Failures: `rate_limited` blocks all server requests until `Retry-After` has passed; `mailbox_full` pauses that
  recipient for ten minutes and emits an `Error` event with code `mailbox_full`; `forbidden` / `not_found`
  (usually a recipient that has not registered its new member list yet) retries after 30 seconds, doubling up to
  five minutes, and emits `mailbox_forbidden` only if refusals last ten minutes; `too_large` halves the envelope
  size and retries, or, for a single item, gives up mailing it (it waits for a direct connection) and emits
  `too_large`; other errors back off exponentially. Each kind of problem is reported once per recipient until a
  delivery to it succeeds again.

**Receiving.** The device reads its mailbox at start, about once a minute while running, and whenever a push
arrives. Each envelope is decrypted; its roster rows are merged first, then each message is checked on its own
by the receiving rules (one that fails is dropped alone). Envelopes are acknowledged to the server, and so
removed from it, after processing, including ones that could not be used. No answers go back through the
mailbox: the author learns of the delivery when it offers the message again over a direct connection and gets
"received".

The server stores only ciphertext. It can neither read nor forge envelope contents, because every roster row
and message inside is signed by its writer. See [security.md](security.md).

### Wake-up

A device asks the server to wake another device (send it a push notification) when:

- a message for it is too large for the mailbox and it is offline;
- this device starts downloading a file and the file's author is offline.

Requests wait five seconds first (a device that connects meanwhile is not woken), go to the same device at most
once every two minutes, and are limited to five per minute in total. A device without a push token, or a server
without credentials for its push service, is simply not woken.

When a device receives a push, it takes in the envelope embedded in the push if there is one, dials the
sender, and reads its mailbox. On platforms where the app can only run briefly in the background, this is how
it comes online for an incoming file or message. Platform specifics are in [app.md](../development/app.md).

### Expiry and cancellation

- **Expiry.** A delivery still `waiting` 30 days after it was written (`Tuning::delivery_ttl`) becomes
  `expired` and is no longer tried. To send it anyway, the user sends it again, which makes a new message. This
  happens mainly without a server (local network only), when the recipient's mailbox stays full, or for
  messages too large for the mailbox. The check runs periodically and at the start of every session.
- **Recipient no longer a member.** When the roster changes so that a recipient is no longer a member, its
  `waiting` and `mailed` deliveries become `cancelled`, in the same transaction as the roster change.
- **This device leaves or is removed.** Every undelivered delivery is cancelled.
- **The author deletes its own message.** Its deliveries are dropped with it: nothing more of it is sent.

## Deleting

There are two actions.

| Action | Method | Effect |
|---|---|---|
| Delete on this device | `delete(item)` | The message disappears here. A running download stops; the partial file and the copy FerryBeam keeps of the file are deleted (exported copies and files outside FerryBeam stay). The ID is added to the deleted record. If this device is the author, nothing more of it is sent. Other devices keep the message. |
| Delete everywhere | `delete_everywhere(item)` | Does the above, then sends a retraction to the message's other parties that are current members. Returns the retraction's ID (or `None` if there was nobody to tell). |

Any party can delete a message everywhere, not only its author.

### Retractions

A retraction is an ordinary message: it has its own stamp, recipients (the target's other parties that are
members), signature, deliveries, mailbox handling and expiry. It never appears in the timeline.

When a retraction from device R for target T passes the receiving rules:

- **T is held here:** if R is a party to T, T is deleted on this device as by `delete` (its file and partial
  file go too). Otherwise the retraction has no effect.
- **T is not held, but was deleted here before:** nothing happens.
- **T is not held and was never seen** (the retraction overtook the message): the retraction is kept. When T
  arrives and passes the receiving rules, it is not stored if a kept retraction for it comes from a party to T
  who is a member now; it is recorded as deleted and answered "received". Kept retractions are limited to 4096
  per sender and 60 days. A retraction whose target stamp lies more than about a second after its own stamp
  (a "future" ID nobody could have seen) is dropped.

Kept retractions from devices that are later removed are dropped; all kept retractions are dropped when this
device leaves its circle.

### The deleted record

Every message deleted or retracted on a device is recorded (`gone` table, about 40 bytes per row) and kept for
the life of the data directory. Re-deliveries (the author resending, the mailbox and the direct connection both
delivering, an old envelope replayed) therefore never bring a deleted message back.

## Messages and the roster

- Messages are accepted only from members and sent only to members. A newly added member's messages wait (no
  answer) until this device has heard of it; a removed member's messages are refused.
- Roster changes never delete messages. After a removal, leaving, or being removed, everything a device holds
  stays; only undelivered deliveries are cancelled.
- The display name of an author or recipient is its current name while it is a member, otherwise the last name
  this device saw.

## Conversations and queries

`timeline(scope, before, limit)` reads one page (at most 500 items), newest first. The scope selects:

| Scope | Messages |
|---|---|
| `Everything` | Every text and file entry held here. |
| `All` | Those sent to "all devices" (`to_all`). |
| `With(device)` | Those not sent to "all devices" whose parties include `device`. |

`conversations()` lists the "all devices" conversation (when there are such messages or at least two other
members) and each other device that is a member or has messages with this one. Its order is the display order, and
every list of whom to talk with or send to shows it as it is. Pinned conversations come first; the pinned ones and
the others are each ordered so:

1. conversations with messages, newest message first;
2. members without messages, last [joined](membership.md) first;
3. "all devices", while it has no messages;
4. devices that are no longer members, newest message first.

`set_pinned(scope, pinned)` pins "all devices" or a member. Pins are local to the device and never synced; a device
that is not a member is not shown as pinned.

`item(id)` reads one item. Each `TimelineItem` lists the recipients with names and, for this device's own
messages, the delivery state per recipient.

## Storage

All message state lives in the node's SQLite database:

| Table | Contents |
|---|---|
| `msgs` | Every message held (own and received, any kind): the signed payload and signature, plus decoded fields for display and queries. |
| `msg_rcpt` | The recipients of each held message, for conversation queries and for checking who may fetch a file. |
| `deliveries` | This device's messages: state per recipient, when written, when last changed, and whether it fits a mailbox envelope. |
| `gone` | IDs of messages deleted or retracted here. |
| `retracts` | Retractions whose target has not arrived. |
| `files` | Local state of each file entry (see [file-transfer.md](file-transfer.md)). |
| `profiles` | Device names and platforms, including devices no longer in the roster, so old messages keep their names. |

## Limitations

- A message reaches only the devices that were members when it was sent; there is no history for new devices.
- A message that has only passed through the mailbox stays "sent" until author and recipient are connected at
  the same time.
- A message the recipient fetched from the mailbox before it had heard of the author (step 3 of the receiving
  rules) is dropped there; it arrives only when the author offers it again over a direct connection.
- At most 64 recipients per message, so "all devices" reaches at most 64 other devices.
- A retraction that arrives before its message is kept for 60 days; a message that arrives after that is shown.
- A member that is a party to another author's messages can stamp retractions ahead of time and so withdraw
  that author's next messages on a device before they arrive; the device never shows them.
- A device that has not yet heard of a removal takes in what members that already know of it write, so its user
  can still pass that content on to the removed device by hand.
- A message stamped far in the future is accepted, does not move any clock, and stays at the top of the timeline
  and the conversation list.
