# Membership: the device roster

This document describes how FerryBeam decides which devices belong together: the device roster, the one rule
that merges rosters, the operations that change them (pairing, removal, leaving, renaming), how changes spread,
and what the model guarantees and deliberately does not. It is for contributors working on the core library
(`crates/ferrybeam-core`) and for anyone reviewing its behaviour. The `Node` methods are documented in
[core-api.md](../reference/core-api.md); the cryptography of pairing tickets and links is in
[security.md](security.md), and frame layouts in [protocol.md](protocol.md).

All membership decisions are made in one place, `crates/ferrybeam-core/src/roster.rs`. That module does no I/O,
is not async and never reads the clock (wall time is a parameter). Pairing (`pair.rs`), the session handshake
(`sync.rs`), the mailbox (`node.rs`, `server_link.rs`) and Bluetooth only carry roster rows to it and act on
the result.

## Terms

| Term | Meaning |
|---|---|
| **Device ID** | A device's Ed25519 public key. It is created on first start and never changes. |
| **Circle** | The set of one person's devices that share content. In the API it is `Circle`, the members with their connection state. |
| **Roster** | Each device's own copy of the membership data: signed records about devices. |
| **Member** | A device whose current status in this device's roster is "present", plus this device itself. |
| **Pairing** | Bringing two devices into one circle with a pairing code (a ticket, shown as a QR code or text). The device that shows the code is the *host*; the one that scans or pastes it is the *joiner*. |
| **Stamp** | A hybrid logical clock value (`hlc.rs`): Unix milliseconds in the upper 48 bits, a counter in the lower 16. A device's stamps strictly increase, and after it has seen a stamp it never writes a smaller one. |

## The roster

A roster holds two kinds of signed records.

| Record | Fields | Who may write it |
|---|---|---|
| **Membership record** | `subject` (the device it is about), `status` (present or removed), `stamp`, `writer`, signature | Any device the receiver already knows. A device may write "removed" about itself (that is leaving), but never "present" about itself. |
| **Profile record** | `subject`, name, platform, relay URL, `stamp`, signature | Only the device itself. |

- Signatures are Ed25519 by the writer (by the subject, for profiles) over all other fields, with a domain
  prefix (`ferrybeam/roster-record/1`, `ferrybeam/roster-profile/1`). Any device may pass a record on; the
  receiver checks only the signature, never who forwarded it.
- The roster keeps **the newest record per (subject, writer)** pair, not one per device. So the record that
  introduced a device is not overwritten by a newer record from someone else, and every device can always work
  out whom it knows. The number of records is roughly twice the number of pairings plus the number of
  removals; there is no pruning. Removed devices keep their "removed" record forever.
- The roster keeps the newest profile per device. Limits: name 128 bytes, platform 32 bytes, relay URL 512
  bytes. A platform name this version does not know reads as `Cli`.
- The roster has its own clock, separate from the clock that stamps messages. It is persisted with the roster.
- On disk the records live in the `roster` table and the profiles in `profiles`. Profiles of devices that are
  no longer in the roster stay in the database, so old messages still show who wrote them.

### Current state and members

The **current state** of a device is the record about it with the greatest `(stamp, writer, status)`. With
equal stamp and writer, "removed" ranks above "present".

When a device **joined** is the stamp of the earliest "present" record about it that is newer than every "removed"
one. It is only used to order devices for display.

What the roster says about a device (`Verdict`):

| Verdict | When |
|---|---|
| `Member` | Its current record says present (or it is this device). |
| `Removed` | Its current record says removed. |
| `Unknown` | There is no record about it. |

This device does not write a "present" record about itself. Whether it is still in a circle depends only on
what others wrote about it: no record, or a newest record that says present, means it is in. While the newest
record about this device says "removed", the device is **on its own**: nobody is a member to it, and every other
device's verdict is at most `Removed` or `Unknown`.

## The merge rule

Whenever a device receives records (a whole roster or a few rows, from a session, a pairing or the mailbox) it
takes them in as follows:

1. Drop records whose stamp lies more than 24 hours past this device's wall clock (`MAX_FUTURE_MS`), so a
   device with a badly wrong clock cannot write records that stay "newest" forever.
2. Drop membership records where `writer == subject` and the status is present (nobody writes itself back in).
3. Accept a record only if its writer is **known**: this device, or a device the roster already has a
   membership record about (present or removed). Records in one batch can introduce each other's writers (A
   wrote "B present", B wrote "C present"), so the batch is gone over repeatedly until nothing more is
   accepted. The set of known devices only grows, so this ends. Records of strangers are never accepted.
4. Check the signature of each record that is about to be accepted.
5. For each `(subject, writer)`, keep the record with the greater rank. Profiles: keep the one with the greater
   stamp, and only for known devices.
6. Move the roster clock forward to the largest accepted stamp, so what this device writes next is newer than
   anything it has accepted.

Records that are not accepted are simply dropped. Nothing is queued for later: rosters are sent whole, so a
record whose writer was not yet known arrives again with the next full roster.

### Why it converges

Each step is a pure function of the record set: the kept record for a key is the maximum of all records seen
for that key, and the maximum does not depend on the order in which records arrive or how they are batched.
The "known writer" filter only depends on records that are themselves kept. Any two devices that have seen the
same records therefore hold the same roster, whatever path (direct, through another device, through the
mailbox) and order the records took. The unit tests in `roster.rs` check this by merging the same records in
every rotation, whole and one by one.

### Learning that this device was removed

If, after a merge, the newest record about this device says "removed", the device **leaves its circle**
(`Roster::reset`):

- The roster is cleared. Only this device's own profile stays, plus one record signed by this device that says
  "this device is removed". When the device left on its own, that is the record it wrote; when another device
  removed it, it signs one now (newer than the removal it learned of).
- All downloads stop, every undelivered message delivery is cancelled, remembered addresses, the roster mailbox
  queue and saved retractions are dropped.
- The node emits an `Error` event with code `removed_from_circle`, then `CircleChanged`.
- **Messages and files are kept.** Partial downloads stay on disk.

The roster is cleared so that a device that is out (a lost phone, for example) does not carry the old circle
into any circle it is paired with later.

While a device is on its own, a device that connects to it gets its roster (its profile and its own
"removed" record) and the connection is then closed. A former member that had not heard learns from that one
record that the device is out.

## Operations

### Pairing

The pairing code itself (single-use secret, lifetime, wrong-guess limits, when the user is asked) is described
in [security.md](security.md). Pairing is one exchange on its own connection (ALPN `ferrybeam/pair/6`); a
device takes part in one pairing at a time (`PairingBusy` otherwise).

```mermaid
sequenceDiagram
    participant J as Joiner (used the code)
    participant H as Host (showed the code)
    J->>H: secret, then J's whole roster
    Note over H: checks the secret (asks its user if needed)<br/>merges J's roster into a copy of its own<br/>writes E1 = "J present"
    H->>J: H's roster (copy, with E1)
    Note over J: merges it, writes E2 = "H present"<br/>stores everything: paired
    J->>H: E2
    Note over H: stores J's roster, E1 and E2: paired
```

1. The joiner connects to the host and presents the ticket's secret, then its whole roster.
2. The host checks the secret. It takes the joiner's roster into a *copy* of its own roster (the joiner counts
   as known for this merge), moves its clock past everything in it, also past records whose writers it does not
   know, and writes `E1` = "joiner present". It answers with the copy and `E1`. Of its stored roster only the
   clock moves.
3. The joiner merges the host's roster and `E1`, writes `E2` = "host present", stores the result and sends
   `E2`. Pairing is complete for the joiner.
4. The host checks `E2` (about the host, written by the joiner, present, valid signature) and stores the
   joiner's roster with `E1` and `E2`. Pairing is complete for the host. Both emit `Paired`.

`E1` and `E2` are written after both rosters were exchanged and both clocks moved past everything either device
had seen, so they are newer than any record either device holds. This is why **pairing always succeeds**
whatever happened before: earlier removals, leaving, mutual removal, or one side not knowing it had been
removed. Where both devices already had other devices, the two circles simply become one.

If the connection breaks before the host receives `E2`, the host has stored nothing and reports
`PairingInterrupted`; the joiner is already paired. On the next session the joiner's roster contains `E1`,
which the host signed itself, so the host recognises the joiner and takes in `E2`. Both end up the same. Pairing
again at that point also works.

The pairing merges do not stop half way to check whether this device is removed; that check runs only after
`E1` / `E2` are written, and by then the new "present" record outranks any old removal.

### Removing a device

`remove_member(id)` writes "id removed". It takes effect at once on this device: nothing more is sent to the
device, nothing it sends is accepted, and every undelivered message to it is cancelled. The record then
spreads:

- to connected members over their sessions;
- into the mailboxes of members that are not connected (the whole roster);
- into the removed device's mailbox, so it learns early. Only the removal record goes there, not the whole
  roster: the removed device might read the mail after joining another circle and would carry this one along.

Removing a device that is not a member does nothing. Removing this device's own ID is the same as leaving.

### Leaving

`leave_circle()` writes "this device removed", sends it to the connected members (waiting at most two seconds
for the sessions to send it) and once into the mailbox of each other member, then resets as described above.
Messages stay; undelivered deliveries are cancelled. A member that missed the record learns it the next time it
connects: this device answers with its roster, which is that record. With no other members, leaving does
nothing.

### Renaming and relay changes

`rename(name)` writes a new profile record. When the device's home relay changes (for example after the relay
setting under "Advanced settings" changed), the node writes a new profile with the new relay URL, so members
can dial it without any lookup service (see [connectivity.md](connectivity.md)). Both spread like any other
roster change and produce `CircleChanged` on the other devices.

## Propagation

The roster is small (a few hundred bytes per device), so it is always sent whole. There are no version vectors
and no retransmission logic.

### At the start of every connection

Every connection between two devices starts with a roster exchange on the sync protocol (ALPN
`ferrybeam/sync/5`):

```mermaid
sequenceDiagram
    participant D as Dialer
    participant A as Acceptor
    D->>A: Hello { whole roster, instance }
    Note over A: merges (strangers' records are dropped)<br/>then looks at D's verdict
    alt D is a member
        A->>D: Hello { whole roster }
        Note over D: merges; A still a member? session runs
    else D is known but removed, or A is on its own
        A->>D: Hello { whole roster }, then closes
    else D is unknown
        Note over A: closes without answering
    end
```

1. The dialer sends `Hello` with its whole roster.
2. The acceptor merges it and then decides by the dialer's verdict: a member gets a `Hello` back and the session
   runs; a known but removed device gets a `Hello` and the connection closes (the device merges it and finds
   itself removed); an unknown device gets nothing. While the acceptor is itself on its own, every dialer gets
   its `Hello` and the connection closes.
3. The dialer merges the answer and decides the same way: if the acceptor is no longer a member, it closes.
4. Either side that finds after a merge that it was removed leaves its circle and closes.
5. While the session runs, a side whose roster changes sends the whole roster again (`Roster` frame). If the
   other side is then no longer a member, the session ends.

The largest `Hello` accepted before the peer is known is 192 KiB, enough for about two hundred devices with
the longest names and relay URLs.

A device dials every member in its roster. A device that was removed without knowing it still dials its old
members, and learns of the removal that way.

### Through the mailbox

When this device changes the roster itself (pairing, removal, profile), each member that is not connected is
noted in an outbox, and the roster is mailed to it through the server mailbox in an encrypted envelope (see
[messaging.md](messaging.md#server-mailbox)). An entry leaves the outbox when the post succeeds, when a direct
session with that device starts (the roster went first on it), or after seven days. A receiving device merges
mailed records by exactly the same rule as records from a session; the envelope's roster is merged before any
message in it, because a message may come from a device the roster introduces.

### Other places that follow the roster

- **Server registration.** The device registers its current members with the server as the list of devices
  allowed to post to its mailbox. The registration is redone when the members change. See
  [server-api.md](../reference/server-api.md).
- **Bluetooth.** The devices a Bluetooth link may belong to are every device in the roster, present or removed.
  Once a link has identified the other device, the same sync handshake runs over it and decides whether the
  session stays. The Bluetooth layer makes no membership decision of its own. See [bluetooth.md](bluetooth.md).
- **Messages and files.** Messages are accepted only from members and sent only to members; files are served
  only to members. See [messaging.md](messaging.md) and [file-transfer.md](file-transfer.md).

## Guarantees

1. **Pairing succeeds in one go.** If two devices can connect, pairing succeeds, and afterwards each is a member
   to the other, regardless of earlier removals, leaving, mutual removal or wiped data.
2. **Convergence.** Devices that have exchanged rosters (directly, through other devices, or through the
   mailbox) hold the same member list.
3. **No strangers.** A device without a valid pairing code never appears in any device's member list.
4. **Removal takes effect.** A device that knows of a removal sends nothing to the removed device and accepts
   nothing from it. The removed device leaves its circle as soon as it connects to any device that knows.
5. **No eviction by old records.** A device is never removed by a record older than its latest pairing. Before
   pairing, both sides exchanged rosters and moved their clocks forward, so every record either had seen is
   older than the two pairing records.
6. **Membership changes delete no content** on any device.

## What the model does not protect against

The model protects two things: strangers cannot get in without a code, and a lost device that has been removed
stops receiving new content once it learns of the removal. Content is end-to-end encrypted throughout. It
deliberately does not defend against the following; each needs unusual circumstances, and each is undone by
pairing again or removing the devices concerned.

1. **A removed device that does not know yet can still act.** Someone who holds your unlocked phone and keeps it
   offline before it learns of its removal can pair it with another FerryBeam device; once both go online they
   are back in your circle. You see an unfamiliar device in your list and remove both; after learning of it they
   clear their rosters and cannot come back through the same phone. The same phone can also remove your other
   devices; they become devices on their own, lose nothing and can pair again. Preventing this would require
   judging whether a writer was a member at the time it wrote, which is exactly the kind of rule this model
   avoids.
2. **A modified client with a device's private key** can do anything a member can.
3. **Mutual removal.** If two devices remove each other, both removals count and both leave. Pair again.
4. **Clocks.** Order is decided by stamps. Small clock differences are absorbed because pairing exchanges
   rosters and moves clocks first. Records stamped more than 24 hours ahead are not accepted, so a device whose
   clock runs a day fast cannot spread its records until its clock is fixed. Two operations that happen closer
   together in real time than the clock difference between the devices (a pairing that was interrupted and,
   seconds later, the host leaving) may be ordered the other way round. Doing the operation again settles it.
5. **A device that left may be merged back with its old circle.** After a device that is out has joined
   another circle, an old member that never heard it left, or a stale mailbox envelope, can merge the two
   rosters, putting the old circle's devices back together. For one person's devices that is usually what is
   wanted. For a removed lost phone to come back this way, one of your devices must never have learned of the
   removal and must contact the phone itself (the situation of item 1).

## Examples

**A third device joins through one member.** B pairs with A, then C pairs with A. B learns of C on its next
session with A: A's `Hello` carries "C present" written by A, whom B knows. C learns of B the same way (A's
roster contains "B present" written by A). All three list two members.

**Joining through a later member.** B uses A's code, C uses A's code, D uses B's code. D's pairing brings
B's roster, including "A present" written by B, so D knows A. When D next meets A, A's roster carries "C present"
written by A, whom D now knows. Because records are kept per (subject, writer), the record that introduced each
device is never overwritten by a newer record from someone else, and all four end up with the same roster.

**Removing a lost phone.** The Mac removes the phone while the phone is offline. The Mac's other members learn of
it on their next session or from their mailbox, and the phone's mailbox receives the removal record. When the
phone next reads its mailbox, or connects to any device that knows (over the network or Bluetooth), it merges
the record, leaves its circle and keeps its messages. If the phone is found again, pairing it with any of your
devices brings it straight back.

**Mutual removal, then pairing.** The Mac removes the iPhone at 14:23:30; the iPhone, offline, removes the Mac at
14:23:39. Later the iPhone scans the Mac's code. The two exchange rosters (both old removals are now on both
sides), then write "iPhone present" and "Mac present", both newer than either removal. Every device that
exchanges rosters with them afterwards lists all of them as members.

**The host missed the confirmation.** The joiner stored `E1` and `E2`, but the connection dropped before `E2`
reached the host. The host shows "pairing interrupted" and has stored nothing. When the joiner next connects,
its `Hello` contains `E1`, signed by the host, so the host knows the joiner, takes in `E2`, and both agree.

**Two circles become one.** A and B are paired; C and D are paired. C uses A's code. Both rosters are merged
during the pairing and then spread through the normal sessions, so all four devices end up members of one
circle.
