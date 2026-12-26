# Wi-Fi link

This document describes the Wi-Fi link: a temporary Wi-Fi network that one device starts and another joins, so
that the two can move files fast when they are near each other but have no fast path (they are on different
networks, one of them has no network, or hole punching failed). It covers the goals, how the core uses the
link, the messages that set it up, when a link is made and ended, and the contract between the core, the
Flutter bridge and the native layers. It is written for developers who change any of those parts. **This
document is the contract: change it first, then the code on every side.**

Terms used here: the *host* is the device that starts the temporary network; the *joiner* is the device that
connects to it. The *link endpoint* is a second iroh endpoint that exists only while a link is up. A *slow
link* is the relay or Bluetooth ([connectivity.md](connectivity.md)).

## 1. Goals and scope

- A large file between two nearby devices does not have to crawl over Bluetooth or the rate-limited relay.
- Neither device loses its normal network: the link runs next to the Wi-Fi connection each of them already has.
- The link carries file bytes only. Messages, the roster and presence stay on the paths they use today.
- It is a shortcut, not a requirement. Whenever a link cannot be made or goes away, files travel as they do
  without it. Nothing waits for a link, and nothing fails because of one.
- There is no setting. The devices decide by themselves; the only thing a user may see is the phone's own
  system prompt asking whether to connect to the computer, and declining it is a valid answer.

Platforms:

| Platform | Role | Requirement |
|---|---|---|
| Windows | host | A Wi-Fi adapter that supports Wi-Fi Direct. |
| Android | joiner | Android 13 (API 33) or later, FerryBeam in the foreground, and either a second Wi-Fi connection next to the current one is supported or Wi-Fi is not connected to anything. |
| Others | none | They never attach a driver; the core then behaves exactly as without this feature. |

A link is always between one host and one joiner, and a device has at most one link at a time.

## 2. Structure

```mermaid
flowchart TB
    Core["Core: crates/ferrybeam-core/src<br/>wifi_link.rs (contract types)<br/>wifi_link_mgr.rs (negotiation, link endpoint, when to make and end a link)"]
    Bridge["Bridge<br/>app/rust/src, app/lib/platform"]
    Native["Native layer<br/>Windows: start and stop the network, admit the joiner<br/>Android: ask the system to join, leave"]
    Core <--> Bridge
    Bridge <-- "MethodChannel app.ferrybeam/wifi_link" --> Native
```

The native layer only brings the network up and down and reports this device's address on it. It does not
know which device is on the other side and moves no data. Everything else is in the core.

## 3. How the core uses a link

Both devices get an IPv6 link-local address on the temporary network. The core does not add that address to
its main endpoint. Instead, while a link is up, each side runs a **link endpoint**:

- the same device key as the main endpoint, so the other side is authenticated exactly as on any connection;
- one UDP socket, bound to this device's link-local address on the link (with its interface, which is what
  makes the operating system send through the link and nowhere else);
- no relay, no port mapping, no discovery;
- it accepts the transfer protocol only ([protocol.md](protocol.md#transfer-ferrybeamxfer3)), with the same
  member check as the main endpoint.

A link has **one connection**. The host dials it, from its link endpoint to the address the joiner announced,
and it stays open for the life of the link. Both devices fetch files over it: each opens one stream per file,
as on any transfer connection, and each serves the streams the other opens. The host is the one to dial
because a computer's firewall lets answers in but not connections from outside. While the link is ready,
every file between the two devices travels on this connection. It has only one path, which is a direct IP
path: the slow-link rules of [file-transfer.md](file-transfer.md) do not hold a file back on it.

When a link becomes ready, the transfer connection the device had made to that member on the main endpoint is
closed, so that downloads in progress continue on the link.

When the link ends, its connection is closed and the link endpoint is dropped. A download that was
running continues from where it stopped over the main endpoint, under the usual rules for the path it finds
there. The main endpoint, the sync session and everything else are never touched by a link coming or going.

## 4. Setting a link up

The two devices agree over their sync session ([protocol.md](protocol.md#sync-ferrybeamsync5)), whatever
path that session is on. The frames are in protocol.md; devices that do not know them ignore them.

```mermaid
sequenceDiagram
    participant J as Joiner (phone)
    participant H as Host (computer)
    Note over J,H: one of them wants a link (section 5)
    J->>H: Want
    H->>H: start the network, start its link endpoint
    H->>J: Offer { name, passphrase }
    J->>J: join the network, start its link endpoint
    J->>H: Ready { joiner address }
    H->>J: the link's connection (on the temporary network)
    Note over J,H: files between the two now travel on that connection
    H-->>J: End (either side, when the link is no longer needed or is gone)
```

- **Want** says "a link with you would help me now, and I can take part in one". The host starts a network
  only after a `Want` from the joiner, and only when the two are near each other (section 5). A host that
  wants a link itself sends `Want` first; a joiner that receives one answers with its own `Want` if it is able
  to join, or as soon as it becomes able while the host is still waiting, and stays silent otherwise. A host
  that cannot serve a `Want` because it is busy with another link answers `End`.
- **Offer** carries what the joiner needs: the network's name and passphrase.
- **Ready** carries the address and port of the joiner's link endpoint. The host dials it; the link is ready
  on each side once that connection is up.
- **End** ends the link, or declines an offer. It is also what each side does on its own when the native layer
  reports the network gone, when the other side's link endpoint stops answering, or when setting up takes too
  long.

The network name is fixed per host (derived from its device ID), because the phone remembers its user's
approval by name. The passphrase is new for every network the host starts.

## 5. When a link is made and ended

A device **wants** a link with a member when all of these hold:

- it is downloading, or waiting to download, a file from that member that is not small;
- the connection it would use for that file is a slow link, or the file is waiting for a faster one;
- the two can form a link: one of them can host and the other can join right now (section 6), judged from
  this device's own abilities and the other's platform in the roster;
- Bluetooth is usable on this device, because nearness is judged over Bluetooth (below);
- no link exists and the pair is not pausing (below).

Only the receiving side of a file wants a link, because only it knows what it is about to pull. A link, once
ready, serves transfers in both directions.

**Near each other.** A link is made only between two devices that have a recognized Bluetooth link with each
other ([bluetooth.md](bluetooth.md)): that is the proof that they are a few metres apart and not at two ends
of the internet. A device that sends or receives a `Want` and has no Bluetooth link with that member looks for
it over Bluetooth for a short time. The host starts its network only once it has both the joiner's `Want` and
a Bluetooth link with the joiner; the joiner joins an offered network only while it has a Bluetooth link with
the host, and declines otherwise. Where Bluetooth is off or not permitted on either device, no link is made.

A link **ends** when no transfer has used it for a while, when either native layer reports it gone, or when
its connection fails.

**Pauses.** When an attempt ends before a link was ready, the same pair waits before the next one. The wait
is the same every time when nothing came of the attempt: the member did not answer, was not near, or was busy
with another link. It grows with each time in a row that a network was started and the link still failed or
was declined, so a user who declined the system prompt is not asked over and over and a computer whose adapter
cannot host is left alone; such failures are forgotten after a day without one. A link that was ready ends
without a pause. Pauses are kept in memory only.

The limits and delays are `Tuning` fields (`wifi_link_*`).

## 6. Native contract

Calls are on the MethodChannel `app.ferrybeam/wifi_link`. The core gives commands; the native layer answers
only with events.

### 6.1 Core → native

| Command | Meaning |
|---|---|
| `Host { ssid, passphrase }` | Start a network with this name and passphrase and admit a device that connects to it. Host platforms only. |
| `Join { ssid, passphrase }` | Ask the system to connect to that network, next to the current Wi-Fi connection. Joiner platforms only. |
| `Stop` | Stop hosting, or leave. Idempotent. |

The Dart side also calls `attach` when the driver is attached to the core (the native layer forgets any earlier
state and reports `Able`) and `detach` when it is taken away (the native layer ends its network).

### 6.2 Native → core

| Event | Meaning |
|---|---|
| `Able { host, join }` | What this device can do right now. Sent when a driver attaches and whenever it changes. |
| `Up { addr, scope }` | The network is up for this device: its IPv6 link-local address on it and the interface number. |
| `Down` | The network is gone, or the last `Host` or `Join` did not succeed. |

### 6.3 Required behavior

- Every `Host` and `Join` ends in exactly one `Up` or one `Down`; a later loss of the network is one more
  `Down`. `Stop` produces no event. A command that arrives while an earlier `Host` or `Join` is still pending
  replaces it: the earlier one is abandoned without an event, and its network, if it came up, is taken down
  before the new command starts. Events carry no reference to a command, so the core treats an event as
  belonging to its latest one.
- `Able.join` is true only while every requirement of section 1 holds, including the app being in the
  foreground. `Able.host` is true only while Wi-Fi is on and the adapter can host.
- The joiner must not give up the device's current Wi-Fi connection to join. If the system could only join by
  replacing it, the native layer reports `Able.join = false` instead.
- The native layer never shows a prompt of its own. The system's prompt on the joiner is the user's decision;
  declining it is a `Down`.
- The host admits whoever connects with the right passphrase and keeps admitting for as long as it hosts. It
  keeps what the system hands it for every device it admitted until it stops hosting, and does not need to
  tell the core that a device connected.
- Nothing about the network outlives the app: a host that exits stops its network, and a joiner leaves no saved
  network behind.

## 7. Security

- The link is only a carrier. Every connection on it is the same end-to-end encrypted QUIC connection, between
  the same device keys, as on any other path, and the link endpoint serves members only.
- The passphrase travels inside the sync session, to a member only, and is used for one network.
- Someone who learns a passphrase, or who sits on the temporary network by other means, is in the position of a
  stranger on a shared Wi-Fi network with that device: they can reach FerryBeam's ports, the link endpoint's
  and the main endpoint's, and are refused there as on any network, and they can reach whatever else the device
  offers on a network of that kind under its firewall settings.
- The network's name is visible to anyone nearby while the host is hosting. It contains nothing but a value
  derived from the host's device ID.

## 8. Limitations

- Only an Android phone with a Windows computer. Two phones, two computers and Apple devices form no link.
- Both devices need Bluetooth switched on and permitted, since that is how they know they are near each other.
- A pause is forgotten when the app restarts, so a user who declined the system prompt can be asked once more
  after a restart while the same file is still waiting.
- The phone must be in the foreground when the link is made.
- The first time a phone joins a given computer, Android asks its user to confirm.
- While a link carries a transfer, both devices share one radio between the link and their own Wi-Fi
  connection, so their other traffic is slower for that time.
- On the computer, multicast that a program leaves to the system's default interface goes to the temporary
  network while it is up, and Windows can leave that default broken for some groups afterwards, mDNS among them,
  until the computer restarts. Local discovery that relies on the default interface is affected.
