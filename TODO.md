# TODO

What has been built, and what is left. Each line is one item; details live in the linked docs or in the code.
Open items are limited to things that must be done or are confirmed in the code. One-off failures seen during
development that never reproduced are not tracked here; if one shows up again, add it with the evidence.
Released changes are listed in [CHANGELOG.md](CHANGELOG.md).

## Milestones

- [x] Core library (`ferrybeam-core`): device identity, pairing, roster membership, point-to-point messages, file transfer with resume, automatic connection choice, server integration, local storage
- [x] Command-line client `ferrybeam` with a background daemon and JSON output
- [x] Server (`ferrybeam-server`) and client library (`ferrybeam-api`): device registration, encrypted text mailbox, push and wake, relay admission
- [x] Official service deployed: rate-limited relay at `relay.ferrybeam.com` and server at `api.ferrybeam.com`, with TLS and SNI routing
- [x] Windows app: tray icon, start with Windows, drag and drop, "Mark of the Web" on received files
- [x] Android app: share sheet, background transfer service, unified release signing key
- [x] macOS app: menu bar, open at login, Gatekeeper quarantine on received files
- [x] iOS app: share extension, push notifications through APNs with a notification service extension, privacy manifest, iPhone only
- [x] Point-to-point messaging: each item goes only to the chosen devices, with per-device delivery status and delete from all devices
- [x] Bluetooth LE transport on all four apps, used when no network path exists
- [x] Slow-link rules for files over the relay or Bluetooth; direct connections unlimited
- [x] Online status from heartbeats
- [x] Received files kept in app storage, with save/export, storage usage and cleanup
- [x] Device roster membership: signed present/removed records merged by "newest wins"; pairing always succeeds
- [x] One pairing flow for QR code and text pairing code, over network or Bluetooth
- [x] Test hooks compiled in only with `FB_TEST_HOOKS`
- [x] Version 1.0.0 uploaded to App Store Connect
- [x] Web version: a full device in a browser worker, through the relay only; live at `https://web.ferrybeam.com`, checked with a phone in Chrome and Safari
- [x] Release workflow (`.github/workflows/release.yml`): Android APK, Mac disk image, Windows installer, Linux packages and the CLI on the download site `dl.ferrybeam.com`, iPhone uploaded to App Store Connect, the web version on Cloudflare; run by hand with a version per platform
- [x] Windows installer (Inno Setup, per user, no questions) and portable zip, and the CLI on the website's download page; the CLI speaks English. Installer checked on a real PC: first install, install over the running app, uninstall
- [x] Linux app 1.2.0 published by the release workflow on the download site: `.deb`, `.rpm` and `.tar.gz` (x86-64), with `linux`, `linux-rpm` and `linux-tar` entries in `latest.json`; tag `linux-v1.2.0`
- [x] Linux app for 64-bit ARM in the release workflow (input `linux-arm64`); not run yet

## Next

### Before public release

Checks:

- [ ] On the official service: send a file through the official relay and confirm the speed limit holds
- [ ] Next Windows release: the uninstaller's "also delete FerryBeam's data?" question has never been compiled or shown; after publishing, uninstall once on a real PC (answer No, data stays), then push the website commit "Install help: the uninstall question about data" (committed in FerryBeam-Website, not pushed)

Store and distribution:

- [ ] App Store: privacy questionnaire, privacy policy and support URLs, review notes
- [ ] Android: keep an offline backup of the release signing key (losing it means existing installs can never be updated)
- [ ] Google Play: personal developer account; first App Bundle upload with the FerryBeam key handed to Play App Signing; closed test with at least 12 testers for 14 days; then apply for production ([google-play-listing.md](docs/development/google-play-listing.md))
- [ ] Google Play: phone screenshots, feature graphic and 512 px icon; the foreground service demo video
- [ ] Google Play: before the first App Bundle upload, give the Play build a switch that leaves out `REQUEST_INSTALL_PACKAGES` and the in-app APK update (Play refuses apps that update themselves and restricts that permission); today the APK and the App Bundle are built from one configuration
- [ ] Google Play: before the app is monetized, move it to an organization account (a personal account shows the full home address once monetized)
- [ ] Android: decide whether Android needs background push (FCM client + Firebase project; the server side exists but has never run against real Google)
- [ ] Windows: code-signing certificate for the app and its installer (until then SmartScreen warns on download)
- [ ] Update signing key: keep an offline backup of the private key ([releasing.md](docs/development/releasing.md#update-manifest))
- [ ] Android: the first release after the update check ships, update an installed copy with "Update" on a real phone (run so far only with a test build on a Pixel 8 with Android 17, against a local update site)
- [ ] Windows: the first release after the update check ships, update an installed copy with "Update" on a real PC (the installer's `/RELAUNCH=1` has never been compiled or run), and confirm the pairings and messages are still there
- [ ] macOS: watch the first release that contains the one-click update (Sparkle): the Developer ID signatures of Sparkle's helpers and their notarization have never run in the release workflow. At the release after it, update an installed copy with "Update" on a real Mac, once with an administrator account and once with a standard account
- [ ] Website: the privacy policy should say that the apps ask the download site for the newest version
- [ ] macOS: decide on the Mac App Store, which requires App Sandbox (the app is not sandboxed today)

Housekeeping:

- [ ] If the repository goes public: remove personal test-device IDs and machine paths from `app/tool/*` and `scripts/*`

### Linux app

The app runs on Linux (`app/linux`): LAN, relay and Bluetooth, tray, notifications, start at login, received
files, packages (`.deb`, `.rpm`, `.tar.gz`), an update prompt that offers the download, and a job in the release
workflow. Checked on Ubuntu 26.04 (GNOME 50 on Wayland, also through XWayland) in a VMware guest: the desktop
features, text and files both ways with the Windows command-line client over the LAN, and Bluetooth-only pairing
and transfer both ways with a Pixel 8 in either link orientation. Bluetooth with an iPhone needs one system
pairing and has open items (below).
Version 1.2.0 is published on the download site; the release workflow's Linux job and package checks passed on
its first run (checked on 2026-12-12 from the job's log).

- [ ] Install the published `.deb` on a real Ubuntu desktop: launcher entry, icon, notifications named
  "FerryBeam", an update offered at the next version
- [ ] arm64: after the first `linux-arm64` publish, install the package on a real 64-bit ARM computer and
  check that the app starts; then add the arm64 downloads to the website's download page and to `README.md`
- [ ] Website: a Linux section on the download page with the three packages and install help
  ([releasing.md](docs/development/releasing.md#linux))
- [ ] Not checked yet: a computer with a real graphics card; logging out and in with "start when you sign in"
  on; KDE and Fedora desktops (the `.rpm` was only installed in a container); a normal build against the official
  relay and server
- [ ] The Linux app turns Impeller off because of flutter#192915 (platform-notes.md); look again at each Flutter
  upgrade
- [ ] Bluetooth on BlueZ before 5.76 (Ubuntu 22.04 and 24.04, Debian 12) serves one device connected in at a
  time ([bluetooth.md](docs/architecture/bluetooth.md#10-limitations)); not tried on such a system. A way
  out would be to only connect out (not advertise) there
- [ ] Linux Bluetooth: removing a device from BlueZ's list also drops the user's block on it, and
  disconnecting a member's paired device when its last link ends (whoever made the connection) cuts whatever
  else uses that device
  ([bluetooth.md](docs/architecture/bluetooth.md#10-limitations))
- [ ] Release workflow: the Linux build image's base image, rustup and the Flutter archive are not pinned
  to checksums ([releasing.md](docs/development/releasing.md#linux))
- [ ] Release workflow, Linux package checks: the `.rpm` check finds the desktop file but neither validates it
  (`desktop-file-validate`) nor looks for the icon, as the `.deb` check does; the missing-library check runs
  `ldd` on the program `ferrybeam` only, not on the libraries opened at run time (`lib/libferrybeam_bridge.so`,
  `lib/libapp.so`), and `if ldd … | grep 'not found'` passes when `ldd` itself fails. Check those libraries
  too and fail when `ldd` fails
- [ ] **Before the first release:** Bluetooth between Linux and an iPhone. BlueZ starts the system's pairing
  with an iPhone by itself; the Linux app registers a pairing agent that lets a member's device pair once, and
  after the bond the computer does not connect to paired devices, waits for them to connect, and registers its
  service again where BlueZ would otherwise not let a paired central link again
  ([bluetooth.md](docs/architecture/bluetooth.md#85-linux-the-systems-pairing)). Checked on 2026-12-12 with an
  iPhone on BlueZ 5.85 (Ubuntu 26.04, GNOME): with an earlier build of this work, after removing the old
  pairing, the first pairing asked once (with a 6-digit code), one tap was enough, and text and files went both
  ways over Bluetooth in airplane mode; with the final code, on that bond, the link came up without any
  prompt, text went both ways, and the link came back after the iPhone's Bluetooth was switched off and on,
  after FerryBeam on the iPhone restarted (tens of seconds each, not measured exactly) and after the Linux app
  restarted (about 20 s). Checked before with a Pixel 8 standing in for the iPhone, paired with the computer
  in the system's sense while linked (the first-contact case), on code without the held-back `HELLO` of a
  peripheral link: phone Bluetooth off and on 5 times, phone app restarted 5 times, BlueZ restarted twice,
  the link always came back with the phone as central (13–58 s; the long ones are the Android app's own 10 s
  set-up limit and 30 s back-off), one registration per ended link (14 in all), no connection attempt to the
  paired phone; text both ways. Unpaired: Bluetooth-only join, text both ways, reconnection after either app
  restarted (except as below), and no registration at all. **Still open:** a new iPhone's first pairing has
  not been run with the final code (the pairing itself is unchanged since the earlier build, but has not run
  together with the later changes); what a declined request and a bond deleted on one side lead to (steps in
  [testing.md](docs/development/testing.md)); an iPad, a Mac, BlueZ 5.64 and 5.72, and desktops with an agent
  of their own running all the time (KDE, blueman) have not been tried; the changes for paired devices'
  reconnection and the held-back `HELLO` need a code review (only a first version of them had one). The
  independent security review is done: finding 1 (the agent's capability let the kernel accept classic
  pairings started by the other device without asking the agent) is fixed by the capability `DisplayYesNo`;
  finding 3 (FerryBeam disconnected any paired device, such as the user's headset, when a link with its
  address ended) is fixed by disconnecting only devices seen to be a member's. Findings 2 (a relay gets a
  bond), 4 (how long and how often a copied address can pair, what a bond allows on a desktop, using it to
  keep a member's path down) and 5 (one request at a time; a stranger's request waits 20 s) are left as they
  are by the owner's decision and listed in [bluetooth.md](docs/architecture/bluetooth.md#10-limitations).
  Found while fixing finding 1 and also listed there: classic pairings that this computer's kernel starts
  itself are still accepted without the agent when the other device claims no input or output (needs the
  computer to be discoverable, or FerryBeam's own connection to end up on classic Bluetooth); the owner is
  informed. Finding 1's chain beyond the kernel's acceptance (the cross-transport keys, BlueZ taking the
  bonded device as a keyboard) and this remaining path were found by reading sources and not tried on a
  device
- [ ] Linux Bluetooth, BlueZ 5.85: a bonded iPhone cannot link after bluetoothd was restarted without the
  computer restarting (a package update, `systemctl restart bluetooth`, a crash), until the computer
  restarts; an iPhone that paired in that state cannot link after the computer restarts. BlueZ's own services
  take 2 more handles after such a restart, and iOS does not notice the move
  ([bluetooth.md](docs/architecture/bluetooth.md#10-limitations)). FerryBeam cannot see or repair it
- [ ] Linux Bluetooth, seen on BlueZ 5.85: after `bluetoothd` was restarted while FerryBeam's pairing agent
  was registered, or when FerryBeam is started again within about 2 s of being stopped, the adapter can still
  be pairable; FerryBeam takes that for another program's agent (`pairing is left to the system's agent`) and
  registers none until the adapter is made not pairable (`bluetoothctl pairable off`) or the computer
  restarts. A new iPhone's first pairing fails meanwhile. Needs a better way to tell whether another default
  agent exists
- [ ] Linux Bluetooth with an Android phone (fix belongs in the Android app): a phone that is the central of
  the link and stays connected while FerryBeam on the computer restarts keeps a dead link, because FerryBeam
  on Android ignores "Service Changed" (it should treat `onServiceChanged` as the link ending). Seen with a
  paired phone and also with one that is not paired: no link for more than 6 minutes, until the phone's app
  was restarted. A paired phone's reconnections also often take about 55 s, because of the Android app's own
  10 s set-up limit (after each registration of the computer's service it looks the services up again, which
  took more than 7 s once) and the 30 s back-off after it
- [ ] Linux Bluetooth: each registration of the service uses up 6 of BlueZ's handles until bluetoothd
  restarts; about 10,900 fit, which lasts months at one registration per ended link of a paired device, but
  someone nearby can use them up in about 30 hours
  ([bluetooth.md](docs/architecture/bluetooth.md#10-limitations)), through the rule about two links in a row
  that received nothing (at most once every 10 s); after that every GATT service on the system fails to
  register until bluetoothd restarts. Suggested: a stricter limit for that rule. Decide whether that needs a cap
- [ ] Owner's call: whether the change to the GATT service's lifecycle (registered again, new handles each
  time) and to the dialling rule (paired devices are not connected to) needs its own security review
- [ ] Linux Bluetooth: a failed outgoing connection removes the device from BlueZ's list even when that
  device has just connected in and not subscribed yet, which disconnects it
- [ ] Bluetooth between Linux and a Mac, an iPad, a Windows PC or another Linux computer has not been tried
  (only with an Android phone, and an iPhone as above)
- [ ] A copy run from the `.tar.gz` has no installed desktop file, so GNOME heads its notifications "Unknown"
  and shows a generic dock icon
- [ ] Decide whether Linux gets an in-app install of updates (it needs administrator rights, so the side that
  has them must verify the package itself) or a package repository; today the app opens the download

### Web version

- [ ] Check in Firefox; in Safari beyond the main flow (storage quota and eviction, background tabs, private windows)
- [ ] Build on Windows: the core code that moved into the platform layer (`sys/native`) has not been compiled there
- [ ] Browser notifications when something arrives
- [ ] Settings page: check with the real core, before or right after the next web release (only seen with the fake backend so far): the automatic download switch, the storage numbers, both clean-ups

### Bugs

Confirmed in the code; each is a small change unless noted.

- [ ] A text fetched from the mailbox before the receiver knows its author is dropped and deleted from the server; it then arrives only over a direct connection, and the sender's status stays "sent" if the two never meet
- [ ] A device's "I left" notice is sent once and not retried, so other members may learn late that it left
- [ ] A join that starts before the Bluetooth driver is attached never uses Bluetooth (`pair.rs` asks
  `ble.active()` once, at the start): seen with `--join` at launch on Android, where the two are milliseconds
  apart; a person entering a code is seconds later
- [ ] Bluetooth-only pairing can time out: a bad link's 10 s identify timeout plus 30 s backoff exceeds the 30 s join deadline
- [ ] "Send now (slower)" is shown over Bluetooth but does nothing when the other device forbids slow links
- [ ] Relaunching right after quitting can show "FerryBeam is already running" instead of retrying
- [ ] iOS: "Save to Files" does not mark a file as exported, so storage cleanup does not treat it as saved
- [ ] Seen once on Linux, not investigated: during a 784 KB file transfer over Bluetooth from an iPhone (about
  23 KB/s) the session logged `peer offline` for 10.6 s while the radio link was up and data flowed (the
  path's round trip had grown from 264 ms to 2908 ms)
- [ ] Seen once on Linux, not investigated: at app start `server_link` logged "delivery refused … 403
  forbidden: sender is not in the recipient's allow list" for three peers
- [ ] Seen once, not investigated: FerryBeam on an iPhone did not answer one connection from the Linux
  computer right after the iPhone's Bluetooth came back on
- [ ] Seen on Linux, not investigated: while a link with a phone that is not paired is up, the Linux app still
  tries about every 31 s to connect to the address that phone advertises from, and fails
- [ ] LAN discovery (mDNS) leaves the choice of interface to the operating system: `iroh-mdns-address-lookup` 0.6.1
  passes no interfaces to `swarm-discovery` 0.6.6. Where a VPN or virtual machine adapter is the default, or the
  default is broken (see the paused Wi-Fi link under Ideas), devices on the same network are not found; with
  internet they still connect through remembered addresses, the relay and hole punching. Known upstream
  (n0-computer/iroh#3533, n0-computer/iroh-address-lookups#26 and its open pull request 7,
  rkuhn/swarm-discovery#33). Wait for upstream. Tried and set aside: a standard mDNS library in its place is not
  seen by released versions; `swarm-discovery`'s named-interface mode loses peers on a healthy network and takes
  replies meant for the system's resolver; a second discovery stack next to the present one works but is not
  worth its cost for this alone

### FerryBeam Plus

Plans that cover a group of devices, started with an activation code or an operator grant, are built: the
server decides who is covered, the official relay reads from covered devices at a higher rate (a patched
`iroh-relay`), and a plan can raise the cap on files over the official relay
([server-api.md](docs/reference/server-api.md), [deployment.md](docs/operations/deployment.md)). Not deployed yet.

- [ ] Deploy: build the patched relay image on the host, set the plan's relay rate, burst and file cap and the
  relay's re-check interval in `.env`, back up the database from then on
- [ ] After deploying, on real devices: redeem a code, send a large file through the relay before and after and
  compare the speed (on the redeeming device at once, on the others within the re-check interval); send a file
  above 100 MiB through the relay; pair a device made with a
  released version and send through the relay both ways
- [ ] The Plus page has not been seen running in the app or the web version (only in widget tests and against a
  fake); look at it in every language once
- [ ] iPhone shows no field for activation codes (App Store rules on unlocking features with one's own codes,
  not checked against the current text); a Google Play build needs the same look
- [ ] Payments: App Store and Google Play purchases, a web checkout for the other platforms, a subscription
  platform that keeps their state, recovery of a plan by e-mail after every device is lost
- [ ] A way to disable an activation code; a device can redeem a multi-use code again after its plan was revoked
- [ ] A transfer that is running when its sender's plan ends stalls once for 7 to 9 s and then continues at the
  normal rate (measured with the patched relay; not traced)
- [ ] An iroh client that sends through the relay at its rate limit drops and redials its relay connection now
  and then (its ping times out); seen about twice a minute at 1 MiB/s with the unpatched relay too, not at
  128 KiB/s. Transfers continue, but while the server is down the relay refuses the redial

### Platform deadlines

- [ ] App Store builds must use the iOS 27 SDK from April 2027
- [ ] When targeting Android SDK 37, check whether `ACCESS_LOCAL_NETWORK` is required
- [ ] Official relay: accept relay protocol v3 only (`min_protocol_version` in `iroh-relay.toml`, plus the key list in
  `relay/entrypoint.sh`) once few devices run a version before 1.3.1, or iroh drops v2. Until then
  GHSA-6c8f-xpqm-ff3v (a device can be cut off from the relay) is not fully closed; after it, older versions cannot
  use the relay at all. Count the versions in use first, from the user agent (`ferrybeam-api/X.Y.Z`) in the access log
  of `api-tls`, which keeps the last 50 MB. Versions before 1.3.0 do not understand "must update"

### Ideas

- [ ] Android: once the app is on Google Play, the Play build is updated by Play; consider Play's in-app update prompt
- [ ] "Leave this group / start over as a new device" in Settings (the core already supports leaving)
- [ ] Paste screenshots and images from the clipboard (Mac ⌘V with image data, iOS)
- [ ] Make QR codes the main pairing path; move the text code to a secondary entry
- [ ] While waiting for approval, say "Select Allow on <device>"
- [ ] iPhone: the first pairing shows four system prompts in a row (Bluetooth on "Add device", camera on "Scan code", then local network and notifications); Bluetooth could wait until it is actually needed
- [ ] Clickable links in messages; one-tap copy for verification codes
- [ ] Mac menu bar and Dock: unread badge, "Send clipboard", drop files on the menu bar icon
- [ ] Desktop quick send: global shortcut to send the clipboard; "Send to FerryBeam" in Finder and Explorer context menus
- [ ] In-app preview for text, PDF and video
- [ ] Notification actions, such as "Copy" on a received text
- [ ] Storage: save several files at once, export a folder, progress for large exports
- [ ] iPhone local discovery (Bonjour or the multicast entitlement); today an iPhone finds LAN peers only through addresses it already knows
- [ ] Faster nearby transfer when two devices share no network. A Wi-Fi link between an Android phone and a Windows PC is built and works on devices (draft phith0n/FerryBeam#39: the PC starts a temporary Wi-Fi network, the phone joins it next to its own Wi-Fi, 42–53 MB/s) but is **paused**: on Windows 11 26H2 any Wi-Fi Direct network an app hosts leaves multicast group memberships without an owner on the virtual adapter, and programs that use the default interface for mDNS, LLMNR or SSDP then fail until the PC restarts. We cannot prevent that, and our own LAN discovery is one of those programs (see Bugs). Pick it up when Windows no longer does this or our discovery names its interfaces; the side effect on other programs stays a decision. Not built: two Android phones, Apple devices among themselves (Network.framework peer-to-peer), an iPhone with an Android phone (Wi-Fi Aware); Bluetooth between Apple devices runs at about 16–17 KB/s
- [ ] iOS: keep transfers running in the background beyond the ~30 s the system allows
- [ ] iPad support
- [ ] Device attestation or accounts so only real FerryBeam installs can register with the server and use the relay
