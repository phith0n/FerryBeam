# Security

This document states what FerryBeam protects against and how, as the code implements it: device identities and key
storage, pairing, encryption on every path, authentication to the server, what the servers can see, the guarantees of
the membership model and what it deliberately does not guarantee, and how input from other devices is handled. It is
for reviewers, contributors touching anything security-relevant, and users who want to know what they can rely on.

## Approach

FerryBeam is for one person's own devices, used by people who know nothing about computers. Security must never get in
the way of normal use: a normal operation succeeds the first time, without waiting and without asking the user to
pair again. The system defends against common risks and high-impact attacks; rare attacks that need special
conditions are documented here as non-goals rather than blocked with extra machinery.

## Goals and non-goals

FerryBeam guarantees:

1. **Content is end-to-end encrypted** on every path. The relay, the server and push services carry only ciphertext
   and cannot forge content.
2. **A stranger without a pairing code cannot join** a circle, read its content, or send content into it.
3. **A removed device receives no new content.** Once a member learns that a device was removed, it stops sending to
   it, accepting from it and serving files to it. The removed device can come back only through a new pairing.

FerryBeam does not defend against:

- **An attacker who holds a device's secret key** (an unlocked stolen device, or a modified client with the key). Such
  an attacker can do everything that member can: read what is sent to that device, send messages, pair new devices,
  remove other devices, and write roster records with chosen timestamps. Members' rosters may then disagree, or a
  removed device may come back into the circle. The remedy is to remove the devices involved again.
- **A removed device that is kept offline** so that it never learns of its removal. Until it does, the actions it takes
  count as a member's. This needs an unlocked device held offline deliberately.
- **Traffic analysis.** The server and relay see who talks to whom and how much (see
  [What the servers can see](#what-the-servers-can-see)).
- **Forward secrecy for mailbox envelopes.** Envelopes are encrypted to the recipient's long-term key; whoever later
  obtains that key can open recorded envelopes. Live connections use QUIC/TLS 1.3 with ephemeral keys.

## Device identity

Each device generates an Ed25519 key pair on its first start. The public key is the **device ID**; it is also the
device's iroh endpoint ID, so every QUIC connection authenticates both ends by their device keys. There are no
accounts, passwords or certificates.

The same key signs everything a device writes. Each use has its own domain-separation prefix:

| Signed object | Prefix / format |
|---|---|
| Message (text, file entry, retraction) | `"ferrybeam/msg/1\0" ‖ payload` |
| Roster membership record | `"ferrybeam/roster-record/1\0" ‖ …` |
| Roster profile | `"ferrybeam/roster-profile/1\0" ‖ …` |
| Request to the server | `FB1\n…` signing input (see [Requests to the server](#requests-to-the-server)) |

Mailbox envelopes and Bluetooth link recognition use X25519 keys derived from the Ed25519 key, with their own
BLAKE3 key-derivation contexts. Exact byte layouts are in [protocol.md](protocol.md).

### Device keys and their storage

The 32-byte secret is kept in `<data_dir>/identity.key`, wrapped by a platform-specific `KeyProtector` before it is
written. A protector that fails to round-trip the key is never trusted with it.

| Platform | Protection |
|---|---|
| Windows | DPAPI, current-user scope. |
| Android | Sealed with ChaCha20-Poly1305 under a random 32-byte key-encryption key (KEK). The KEK is stored encrypted with AES-256-GCM under a key that never leaves the Android Keystore. Without a KEK the key is stored unwrapped, relying on the app's private storage. |
| macOS | Sealed the same way; the KEK is kept in the user's login keychain with checks on its access list. Without the KEK the app does not start; it never falls back to an unprotected key and never replaces a key it could not open. |
| iOS | Sealed the same way; the KEK is in the data-protection keychain in FerryBeam's own access group, accessible after first unlock, this device only (not synced to iCloud, not restored onto another phone). No fallback, as on macOS. |
| Linux app | Stored as is in a file only the owner can read (mode `0600`), in a data directory the app creates for its owner only (mode `0700`; a directory that already exists, for example one the user copied there, keeps the mode it has, and the key file is `0600` either way). No keyring: one that is locked or missing would stop the app from starting. If the permissions cannot be set, no key is written. |
| CLI | Stored as is in a file only the owner can read (mode `0600` on Unix, an owner-only ACL on Windows). If the permissions cannot be set, no key is written. |
| Browser (web page) | Sealed the same way, in the page's origin private file system. The KEK is stored in IndexedDB encrypted with AES-256-GCM under a `CryptoKey` the browser generated as non-extractable. Without the KEK the device does not start; no fallback, and a key that does not open is never replaced. |

A browser offers a page no keychain, so the browser row is weaker than the others. It keeps the identity key from
being read as plain bytes out of the origin's stored files, and no script can export the key that wraps the KEK.
It does not protect against script that runs in the page's origin (the page as served, anything injected into it,
an extension with access to the page): such script can have the browser decrypt the KEK, or simply use the running
device. Nor against someone who can read the browser's profile on disk: browsers do not keep non-extractable keys in
the operating system's key store. What protects a web device is therefore the integrity of the page itself: it loads
no code from other origins, runs under a Content-Security-Policy without inline script or `eval`, and connects only
to the relay and the server (see [web/README.md](../../web/README.md)). A user of the web page trusts the host that
serves it in a way a user of the apps does not.

On iOS, the notification service extension decrypts mailbox envelopes in pushes while the app is not running. It holds
the envelope-opening key (the X25519 form of the device's secret scalar, which can also sign as the device) in a
keychain item shared only with the app through the app group, with the same accessibility as the KEK.

## Pairing

Joining a circle requires a **pairing code** (ticket): the host's device ID, addresses, an expiry time and a one-time
16-byte random secret. Holding a valid code is what admits a device.

- **Lifetime and single use.** A QR code is valid 60 s (the app shows a new one every 30 s); a text code 10 minutes.
  A secret is consumed by its first correct use. The app voids all unused codes when the pairing page closes
  (`Node::void_pairing_tickets`).
- **Confirmation.** A text code can be passed on to someone else, so when it would add a device to an existing circle
  the host's user confirms the request (showing the joining device's name and platform). A QR code is never confirmed:
  it has to be scanned from the host's screen while it is shown. The joining side is never asked; using the code is its
  user's consent.
- **Secrecy on screen and in logs.** The secret is encoded at the end of the ticket; the app shows a text code with
  its last 48 characters masked, so what is visible on screen is not enough to pair. Tickets are redacted in debug
  output and the secret is never logged.
- **Guessing limits.** The host answers a wrong secret after a 500 ms pause. Wrong secrets that share the first 4 bytes
  of a live ticket count against that ticket, which is voided after 5 of them; wrong secrets that match no ticket void
  nothing. Nothing is held against the device that sent them, so a user who tried a withdrawn code a few times can
  still pair with the right one. A host serves at most 16 pairing connections at a time, at most 2 per device, and
  keeps at most 8 requests waiting for its user.
- **Bounded work for strangers.** Before the secret is verified, the host reads one frame of at most 4 KiB; the joining
  device's roster is read only after the secret matched.
- **Right host.** The joining device dials the device ID in the ticket and QUIC authenticates that key, so a stranger
  who copies a ticket's addresses cannot pose as the host.

Pairing ends with each device writing a signed "the other device is present" record. The host stores nothing until it
receives the joining device's record. Membership rules are in [membership.md](membership.md).

## Encryption on every path

| Path | Protection |
|---|---|
| Direct connection (LAN or hole-punched) | QUIC with TLS 1.3, both ends authenticated by their device keys (iroh). |
| Relay | The same QUIC connection; the relay forwards encrypted packets and never holds a key. |
| Bluetooth LE | The same QUIC connection carried inside an additional link encryption (ephemeral X25519 per link, ChaCha20-Poly1305). Advertisements carry no device identifier, and a link is attributed to a device only after it proves knowledge of a key shared by two members or of a live ticket secret. Membership and end-to-end encryption are still decided by QUIC and the protocols above it; the Bluetooth link is treated as an untrusted cable. On Linux the system may pair (bond) with a member's device that asks for it, such as an iPhone; nothing relies on that bond. FerryBeam's pairing agent says yes only for an address at which a member's device is recognized, while that link is up and for 5 minutes after. A bond is not limited to members, though: since a Bluetooth address can be forged, someone nearby who copies that address in time (or relays a member's link) can get one too, and while FerryBeam's agent makes the adapter bondable the kernel accepts some classic Bluetooth pairings without asking any agent. On a desktop a bonded device may, for example, be accepted by the system as a keyboard. None of this gives a FerryBeam link or content. See [bluetooth.md](bluetooth.md), sections 8.5 and 10. |
| Mailbox | Sealed envelope encrypted to the recipient: ephemeral X25519 with the recipient's key, BLAKE3 key derivation, ChaCha20-Poly1305 with the recipient bound in. Every message and roster record inside is also signed by its author, so the server cannot forge content and the sender it reports is not trusted. |
| Push | The push payload carries at most the same sealed envelope, plus the sender's device ID. |

File content is additionally verified: a received file must hash (BLAKE3) to the value its author signed in the file
entry, whichever device served it.

## Requests to the server

Every authenticated request to `ferrybeam-server` carries the device ID, a millisecond timestamp, a 16-byte random
nonce and an Ed25519 signature over
`FB1\n<METHOD>\n<path with query>\n<timestamp>\n<nonce>\n<hex SHA-256 of the body>`. The server rejects timestamps
more than 5 minutes off its clock and nonces it has already seen from that device within the window. Header formats
and test vectors are in [server-api.md](../reference/server-api.md#authentication).

Authorization is by membership as the devices declare it: a device registers an `allow` list of its other members,
and only those devices may post to its mailbox or wake it. The core re-registers whenever the members change, so a
removed device loses that permission. The relay's admission callback is authenticated with a bearer token on the
internal network between the relay and the server.

## What the servers can see

| Party | Sees | Does not see |
|---|---|---|
| Relay | Device IDs and IP addresses of connected devices, which devices exchange packets, and how much and when. | Any content; QUIC is encrypted end to end. |
| Server | Registered device IDs, platforms, push tokens, `allow` lists (so which devices form a circle), which devices were removed from a circle, plans and the codes used for them, and the sender, recipient, size and time of each envelope. Client IP addresses. | Message text, file names, roster contents, files. Files never go through it. |
| FCM / APNs | That a push was sent to a device, the sender's device ID, and the sealed envelope when one is embedded. | The content of the envelope. |
| Apple's App Store lookup | The IP address and time of the iPhone app's update check, for the bundle identifier `app.ferrybeam`. | Which device or user asks; the request carries nothing else. |
| Download site | The IP address and time of an app's update check and of a package download. | Which device or user asks: the requests carry no device ID, only the version of the app's library as the user agent. |

The server keeps envelopes until they are acknowledged or expire (7 days by default).

## Membership security

The membership model is described in [membership.md](membership.md). Its security properties rest on these checks:

- **Signed records from known writers.** A roster is a set of signed "present" / "removed" records. A device takes in
  a record only when its signature verifies and its writer is a device it already knows (or the device it is pairing
  with), and ignores records stamped more than 24 hours in the future. A stranger's records are dropped.
- **Sessions with members only.** At the start of every sync connection both devices exchange rosters, and the
  connection continues only if each considers the other a member. A device that is known but removed receives the
  roster (so it learns it is out) and is disconnected; an unknown device receives nothing.
- **Content rules.** A message is stored only if its signature verifies, its author is a current member, this device is
  among its recipients, and, on a direct connection, the author is the device at the other end. Messages are never
  forwarded. Transfer connections are accepted from current members only, and a file is served only to the recipients
  of its message; every other request gets the same "not found" answer.
- **Removal.** When a member learns of a removal it closes the removed device's connections, stops delivering to it,
  refuses its messages and files, and drops it from its server registration. The removed device learns of its removal
  the next time it reaches any member that knows, or through its mailbox.

The non-goals listed [above](#goals-and-non-goals) apply here: a holder of a member's key can write records that make
rosters diverge, and mutual removals or a removed device kept offline can produce outcomes that a new pairing fixes.

## Input from other devices

Everything received is treated as untrusted:

- **Sizes before allocation.** Every frame has a maximum length that is checked before memory is allocated, and buffers
  grow only with bytes that actually arrive (limits in [protocol.md](protocol.md#framing)). Messages, recipient lists,
  names and paths have their own limits.
- **File names and folders.** Names and relative paths announced by a peer are sanitized before anything is created:
  path separators, `..`, control characters, characters illegal on Windows, Windows device names (`CON`, `COM1`, …),
  and Unicode characters that look like separators or reorder text are removed or replaced. Components are capped at
  200 bytes and folders at 32 levels. Files are written only under `<data_dir>/files/received/`, first as `.fbpart`
  files, and renamed to their final name only after the hash check.
- **Mark of the web.** Received files are marked so the operating system checks them before they are opened: on
  macOS the `com.apple.quarantine` attribute, on Windows a `Zone.Identifier` stream with `ZoneId=3` (Internet). A file
  that cannot be marked still lands, as in browsers.
- **Display names** from peers have control characters removed and are capped at 128 bytes.

## App updates

The apps for Windows, macOS, Linux and Android ask the download site for the newest version, and the Windows and
Mac apps install it when the user clicks "Update", so the answer decides what code runs. It is trusted only through
a signature:

- The update manifest is signed with an Ed25519 key kept outside the download site (a secret of the release
  workflow). Every app carries the public key and verifies the signature before it reads anything from the
  manifest. Whoever controls the download site, its domain or the connection to it can withhold updates, but can
  neither announce a version nor name a package.
- The release workflow reads the published manifest the same way: it continues only from a text whose signature
  verifies, and adds only what the run itself built. A manifest changed on the site is therefore never signed
  again; the publish stops instead.
- The manifest gives each package's address, size and SHA-256. The address must be on the manifest's own site
  and redirects are not followed. The Windows app writes the download to a temporary file, stops as soon as more
  bytes than announced arrive, and starts the installer only after size and hash match.
- An app accepts only a version higher than its own, so an old manifest played back cannot move it to an older
  version; it can at most offer a release that is newer than the app but no longer the newest.
- The manifest also carries each version's release notes and two thresholds per app: a copy older than
  `important_below` is told the update is important (it is reminded at every start and cannot put the update off),
  and a copy older than `required_below` refuses to send until it is updated. Like everything else, they are
  read only from a text whose signature verified. The notes are shown as plain text, with control characters
  removed and nothing turned into a link. A threshold never reaches past the version the manifest itself
  offers, so only a copy that has an update to go to is affected, and its history and received files stay
  usable. An app remembers the last important or required answer for its own version: keeping the manifest away
  from it does not lift the state, and only a verified manifest without the threshold does. Whoever controls
  the download site without the key can therefore keep a copy from learning that an update is important, or
  play back an older signed manifest whose threshold has since been taken back; the holder of the key can stop
  older copies from sending, which is less than what that key already allows.
- The Android app (installed from the APK) downloads the new APK the same way, with size and hash checked,
  into a folder of its own in the app's private cache, and hands it to the system's package installer by name,
  so no other app that opens APK files gets it. The system asks the user before installing, and refuses a
  package that is not signed with the key of the installed app or that is older than it.
- The Mac app hands the update to its updater, Sparkle, which reads a second file on the download site, the Mac
  update feed. The feed and the disk image it names are each signed with the same Ed25519 key as the manifest,
  and the app carries its public key. Sparkle refuses a feed whose signature does not verify, however long it
  has failed (`SUSignedFeedFailureExpirationInterval` is 0; Sparkle's default reads an unsigned feed from 20 days
  after a copy first met one that failed), and a disk image whose signature does not verify before it opens the
  image. One exception remains, for changing the key: a disk image signed with FerryBeam's Developer ID is
  accepted when the key in the app inside verifies the signature that the feed gives for the image. The feed
  still has to verify with the key the installed app carries, so this takes the update key too. Whoever controls
  the download site without that key can withhold a Mac update, serve the signed feed of an earlier release (a
  copy older than that release installs it; an installed version is never replaced by an older one), or make
  Sparkle fail. When
  Sparkle fails or finds nothing, the app opens the disk image's address in the browser, as a copy that cannot
  update itself does: what the user then downloads is checked by Gatekeeper only. An update that Sparkle
  installs is not checked by Gatekeeper or the notary service; the update key decides.
- The Windows copy from the portable zip only opens the package's address in the browser, and nothing checks the
  downloaded zip: it is as trustworthy as a download from the website.

- The iPhone app asks Apple's App Store lookup for the store's version, since only the store can update it.
  That answer is not signed; it is used for nothing but showing that a newer version exists and opening the
  app's App Store page, whose address the app builds from the numeric app ID in the answer and which the native
  side opens only on `apps.apple.com`. A false answer can at most show a notice for a version the store does
  not have. The notes and thresholds of the signed manifest's `ios` entry apply only as far as the store's
  version goes (the notes when the store has exactly that version, a threshold when the store's version has
  reached it), because the manifest records a version days before the store has it. A false store answer
  can thus make a threshold that the signed manifest does carry take effect early, and nothing else.

The format and the key's handling are in [releasing.md](../development/releasing.md#update-manifest), the Mac
update feed's in [releasing.md](../development/releasing.md#mac-update-feed).

## Logs

Secret keys, ticket secrets, push tokens and message content are never logged. The diagnostics log masks public IP
addresses (private, loopback and VPN ranges are kept) so it can be shared for support.

## No external debug entry points in release builds

Test hooks and debug launch parameters exist only in builds made with the compile-time flag `FB_TEST_HOOKS`
(`--dart-define=FB_TEST_HOOKS=true`; mirrored as `BuildConfig.FB_TEST_HOOKS` on Android and a preprocessor define on
Windows). In builds for users the flag is a compile-time `false`, so the guarded code is removed. Builds with the flag
are separate apps (for example `app.ferrybeam.dev` on Android) with their own keychain and Keystore entries and do not
use the official services. The core's own test switches (path overrides, roster injection and similar) exist only with
its `test-utils` Cargo feature, which the app and the CLI do not enable.

The CLI's local control channel listens on `127.0.0.1` only and requires a random 256-bit token from a file readable
only by the user; the client first checks that the listening process holds that token.

## Limitations

- A device that has been removed is still registered with the server until it notices, so it can still connect to the
  official relay; it cannot reach any content, because members refuse its sessions.
- The relay's speed limit applies per connection, not per device or user. The relay asks the server about each connected
  device at an interval: until it asks again, a device whose plan has ended keeps the plan's speed, and one the server
  no longer admits stays connected. While the server does not answer, this lasts as long as the connection.
- Any registered device can try activation codes. A rate limit per device and the length of the codes (75 random bits)
  make guessing one hopeless.
- Any member of a circle can report the others as removed and keep the plan for itself; members are trusted, and each
  can remove the others anyway.
- When no device of a circle runs a version that reports removals, a removed device stays covered until the plan ends
  and brings devices it pairs with into the plan, up to the plan's device limit. Extending the plan while it still runs
  keeps every device it covers, including such a one; a plan that has ended starts again with the redeeming device
  alone.
- The server learns the shape of each circle from the registered `allow` lists, and which devices were removed from it.
- The update signing key is a secret of the release workflow, next to the keys that sign the packages themselves:
  someone who takes over the repository's release workflow can publish an update that the apps accept. The Windows
  installer carries no code signature of its own, so there the manifest's signature is the only check.
- Bluetooth link recognition reveals the rough size of a circle (the number of tags, in steps of 8) to a device that
  connects; see [bluetooth.md](bluetooth.md).
