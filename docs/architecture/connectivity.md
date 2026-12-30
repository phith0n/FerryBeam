# Connectivity

This document explains how FerryBeam devices find and reach each other: dialing by device ID, local discovery, hole
punching and relay fallback, the relay and server settings, how presence and connection states are determined, and
which rules apply to file bytes on slow links. It is for developers working on networking, and for operators who want
to know what the official relay and server are used for. Wire formats are in [protocol.md](protocol.md); Bluetooth
has its own document, [bluetooth.md](bluetooth.md).

## Terms

- **Device ID**: a device's Ed25519 public key. It is also the device's iroh endpoint ID, so a device is dialed by
  its key, not by an address.
- **Direct connection**: QUIC over an IP path between the two devices, on the local network or hole-punched across
  the internet. Never limited.
- **Relay**: an `iroh-relay` server that forwards encrypted QUIC packets when no direct path works.
- **Slow link**: the relay or Bluetooth. Large files have rules on slow links (see
  [below](#slow-links-and-file-rules)).
- **Server**: `ferrybeam-server`, which keeps device registrations, the mailbox, push tokens and plans, and decides who
  may use the official relay and how fast.
- **Plan**: FerryBeam Plus. It covers a person's devices and raises the limits of the official relay (see
  [below](#limits-of-the-free-official-relay)).

## Reaching a device

Every device runs one iroh endpoint bound to its device key. To dial a member, the core gives iroh every address it
knows for that device:

| Source | What it adds |
|---|---|
| The member's profile in the roster | The relay URL the member last announced. |
| This device's relay configuration | Every relay this device is configured with, in addition to the announced one. Two devices that both restarted and picked different home relays still find each other, because iroh sends the handshake through every relay it is given. |
| Remembered direct addresses | Up to 8 IP addresses per member, taken only from paths that actually carried traffic both ways. Addresses from a pairing ticket are used for that pairing only and are not remembered. |
| mDNS | Addresses of members on the same local network (service name `ferrybeam`). Seeing a member on mDNS also wakes its dial loop at once. |
| Bluetooth | A link to the member, if one is up (see [bluetooth.md](bluetooth.md)). |

iroh sends the QUIC handshake to all of these and continues on whichever path answers. A connection that starts on a
relay is upgraded to a direct path as soon as hole punching finds one that works both ways; a direct connection falls
back to the relay when the direct path breaks. Both happen inside one QUIC connection, without interrupting a session
or a transfer. With Bluetooth enabled, the core installs a path selector that ranks IP paths first, then the relay,
then Bluetooth, and within a rank prefers the lowest round-trip time.

The endpoint reuses its UDP ports (one IPv4, one IPv6) across restarts, so the addresses other members remember stay
valid. A device announces a change of its home relay by writing a new signed profile into the roster, which reaches
the other members on their next connection.

### Long-lived sessions

Each device keeps one **sync session** (a long-lived QUIC connection, see
[protocol.md](protocol.md#sync-ferrybeamsync5)) with every member. A dial loop per member redials when the session
ends: first after 0.5 s, doubling up to 30 s. A member that stays unreachable is dialed less often to save battery:
at most every 2 minutes after 10 minutes, every 5 minutes after an hour. A member found on mDNS, a push from it, or a
network change dials again at once.

Both devices dial each other, so two connections can appear at the same moment; both sides keep the same one (rules
in [protocol.md](protocol.md#duplicate-sessions)). When a peer restarts, its new connection replaces the old session
immediately instead of waiting for the old one to time out.

File bytes use a separate **transfer connection**, opened on demand and closed after 30 s without use.

### Dialing a pairing code

A pairing ticket names the host's relay and its direct addresses. The joining device dials the relay alone first and
adds the direct addresses only after 5 s (or as soon as the relay attempt fails). The reason is one-way reachability:
the QUIC handshake continues only on the path whose packet arrives first, and a direct address that reaches the host
but cannot be answered on (for example from an office network into a guest Wi-Fi) would otherwise stall the handshake
although the relay works. A device that has just come online and is not yet connected to its own relay waits up to
30 s for it before giving up on the relay path. Bluetooth is tried at the same time, but for 25 s longer
([bluetooth.md](bluetooth.md#52-dialing-and-one-link-per-pair)); the first connection that succeeds is used.

Regular sessions do not use this head start: both sides dial, so if one direction is stuck on a one-way address, the
other direction connects.

A device creating a ticket waits up to 5 s for its home relay so the ticket can name it. A device without internet
access issues tickets with only its direct addresses.

## Relay and server settings

Two settings decide which servers a device uses. Both are under "Advanced settings" in the app; the defaults need no
choice.

| Setting | Values | Default |
|---|---|---|
| `relay` (`RelayChoice`) | `Official` (FerryBeam's relay, `https://relay.ferrybeam.com`), `IrohPublic` (iroh's public relays), `Custom(url)` (a self-hosted relay) | `Official`; this is what "nothing chosen" means and it is never stored |
| `relay_policy` (`RelayPolicy`) | `Default` (servers are used), `Offline` (no relay and no server at all: only mDNS, ticket addresses and Bluetooth) | `Default` |
| `server_url` | A FerryBeam server URL, or unset for the official server `https://api.ferrybeam.com` | unset |

The app presents these as one choice: the official service, iroh's public relays, a custom relay, or "LAN only"
(`relay_policy = Offline`). Whatever is chosen is used; there is no probing and no fallback to another choice.
App builds with test hooks, the CLI with `FERRYBEAM_NO_OFFICIAL_SERVICES` set, and the core's tests start the node
with `official_services = false`: an unset relay then means iroh's public relays and an unset server means no server,
so development never touches the official services.

Members do not have to use the same relay: each device announces its own, and is dialed there.

## The server's role

The server is not needed for devices to talk to each other. It does five things, all over HTTPS with requests signed
by the device key (see [security.md](security.md#requests-to-the-server) and
[server-api.md](../reference/server-api.md)):

1. **Registration** (`PUT /v1/device`): the device's platform, its push token if it has one, and its `allow` list,
   which is the other members of its circle. The core registers again whenever the members or the push token change.
   At start-up it waits up to 3 s for the registration before connecting to the relay, because the official relay
   admits registered devices only.
2. **Mailbox**: other devices that are allowed may post sealed envelopes (up to 16 KiB each) for this device; it reads
   and acknowledges them. Used for messages and roster updates to members that are offline.
3. **Push and wake**: when an envelope arrives, the server sends a `mail` push to a device that registered a push
   token, with the envelope inside when it is small. The server supports FCM and APNs; of the apps, only the iPhone
   app registers a token (APNs), so the other devices rely on polling their mailbox. A device that wants a file from an
   offline member asks the server to send that member a `wake` push.
4. **Relay admission**: `iroh-relay` calls `POST /internal/relay-auth` for every connecting client; the server admits
   devices that are registered, and names a higher speed for those a plan covers.
5. **Plans**: the server knows which devices a plan covers and until when. A device learns it from its registration
   and remembers it until the plan ends. Every mailbox answer names the end of the plan; when that is news, the core
   registers again. The rules are in
   [server-api.md](../reference/server-api.md#plans).

Under the `Offline` policy the core sends no request to any server.

## Presence and connection states

A member is online exactly when its sync session answers. QUIC sends keep-alive packets every 5 s and declares a
connection dead after 30 s of silence. In addition, the core checks a session on demand by sending a `Ping` and
waiting for any frame back, for four round trips of the current path (at least 2 s, at most 15 s). A session that does
not answer is closed, the member is reported offline, and the dial loop takes over. Checks are requested when:

- a message was sent and nothing came back from the member within 4 s,
- the network changed (`Node::network_changed`, which also redials every member),
- the app came back to the foreground (`Node::check_presence`).

For the device that is asked, a `Ping` is also a reason to look for sessions that can leave Bluetooth
([bluetooth.md](bluetooth.md#53-path-selection)).

The state reported for each member (`ConnState`) follows the path the session's QUIC connection currently sends on:

| State | Meaning |
|---|---|
| `Offline` | No session. |
| `Direct` | An IP path (local network or hole-punched). |
| `Relay` | Through a relay. Any path that is neither IP nor Bluetooth counts as the relay. |
| `Bluetooth` | Only over Bluetooth LE. |

While no path is selected yet, a connection counts as being on a slow link (the relay before Bluetooth). A drop from
`Direct` to a slow link is reported only if it lasts 3 s, since path re-selection often returns within a moment. The
member list also shows whether the member has received this device's current roster (`in_sync`) and the round-trip
time.

## Slow links and file rules

Messages and roster updates travel on any path. File bytes have rules on slow links; a direct connection is never
limited. The receiving device's `slow_files` setting decides (by default, files above 10 MiB wait for the user's
agreement or a direct path), and on a shared relay (the official relay or iroh's public relays) files above 100 MiB
never go over the relay at all, unless a plan sets a higher limit for the official relay. The path that counts is the
one the sender sees, checked before every chunk, so a transfer moves on or holds back as the path changes. The full
rules and states are in
[file-transfer.md](file-transfer.md#slow-links); wire details in [protocol.md](protocol.md#transfer-ferrybeamxfer3).

## Limits of the free official relay

| Limit | Value (default) | Enforced by |
|---|---|---|
| Who may use the relay | Devices registered with the server | `iroh-relay` admission callback to `ferrybeam-server` |
| Speed | 128 KiB/s per client connection, 256 KiB burst (data sent into the relay) | `iroh-relay` (`[limits.client.rx]`, set at deployment) |
| File size over a shared relay | 100 MiB per file | The app and the core, on both ends of a transfer |
| Mailbox | 16 KiB per envelope, 1 MiB per device, kept 7 days; request rate limits | `ferrybeam-server` (see [server-api.md](../reference/server-api.md#quotas-and-rate-limits)) |

A plan raises the speed and the file size on the official relay; the server sets both values. The relay takes a
connection's speed from the server when the device connects, so the core reconnects after a code was redeemed on the
device; other devices get the speed when they next connect. File size is checked on both ends, so
a larger file needs both devices to know of the plan.

The relay sees only encrypted QUIC packets; the size cap is enforced by the clients because the relay cannot see
files. Deployment settings are in [deployment.md](../operations/deployment.md).

## A device in a browser

A web device (platform `web`, the web version of FerryBeam) runs the same core in a browser worker, but a browser
gives a page no sockets: its endpoint has no IP path, no mDNS, no port mapping and no Bluetooth. It reaches other
devices, and they reach it, **through its relay only** (a WebSocket to `wss://<relay>/relay`; `https://<relay>/ping`
measures it).

- Every connection with a web device is on the relay, on both ends; it never becomes direct. Its state is `Relay`
  or `Offline`, and every file to or from it is on a slow link: files above the receiver's `slow_files` limit wait
  for agreement, and on a shared relay files above 100 MiB (or the higher limit of a plan) never travel at all. The
  web page refuses to send such files and says so about received ones; the app does not suggest a faster connection
  for a file whose other end is a browser.
- Pairing codes it makes carry its relay URL and no direct addresses.
- It is online only while its page is open; a closed page is an offline device and texts for it wait in the mailbox
  ([messaging.md](messaging.md)). It registers no push token, so the server cannot wake it.
- Which relay and server it uses is fixed when the page is built: the production build uses the official ones,
  test builds name their own ([web.md](../development/web.md#builds-and-the-servers-they-talk-to)).

## Bluetooth

When two devices have no network in common but are near each other, the app carries the same QUIC connections over
Bluetooth LE. Bluetooth is a slow link and the lowest-ranked path; pairing, sessions and transfers run over it
unchanged. When a network is available again, a session moves back to a direct path or the relay without being
interrupted. See [bluetooth.md](bluetooth.md#53-path-selection).
