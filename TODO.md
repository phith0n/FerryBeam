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
- [x] Release workflow (`.github/workflows/release.yml`): Android APK, Mac disk image, Windows installer and the CLI on the download site `dl.ferrybeam.com`, iPhone uploaded to App Store Connect, the web version on Cloudflare; run by hand with a version per platform
- [x] Windows installer (Inno Setup, per user, no questions) and portable zip, and the CLI on the website's download page; the CLI speaks English. Installer checked on a real PC: first install, install over the running app, uninstall

## Next

### Before public release

Checks:

- [ ] On the official service: send a file through the official relay and confirm the speed limit holds
- [ ] Next Windows release: the uninstaller's "also delete FerryBeam's data?" question has never been compiled or shown; after publishing, uninstall once on a real PC (answer No, data stays), then push the website commit "Install help: the uninstall question about data" (committed in FerryBeam-Website, not pushed)

Store and distribution:

- [ ] App Store: export compliance (`ITSAppUsesNonExemptEncryption`), privacy questionnaire, privacy policy and support URLs, review notes
- [ ] iPhone: the release workflow's automatic export-compliance answer has not worked yet. For 1.2.0, App Store Connect's API listed the build 17 minutes after the upload (TestFlight showed it earlier), accepted the answer, and the build still read as unanswered; it was answered by hand. At the next iPhone release, read the log of the `iOS export compliance` job, which shows what App Store Connect returned, and fix the answer accordingly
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

### Web version

- [ ] Check in Firefox; in Safari beyond the main flow (storage quota and eviction, background tabs, private windows)
- [ ] Build on Windows: the core code that moved into the platform layer (`sys/native`) has not been compiled there
- [ ] Browser notifications when something arrives
- [ ] Settings page: check with the real core, before or right after the next web release (only seen with the fake backend so far): the automatic download switch, the storage numbers, both clean-ups

### Bugs

Confirmed in the code; each is a small change unless noted.

- [ ] A text fetched from the mailbox before the receiver knows its author is dropped and deleted from the server; it then arrives only over a direct connection, and the sender's status stays "sent" if the two never meet
- [ ] A device's "I left" notice is sent once and not retried, so other members may learn late that it left
- [ ] Bluetooth-only pairing can time out: a bad link's 10 s identify timeout plus 30 s backoff exceeds the 30 s join deadline
- [ ] "Send now (slower)" is shown over Bluetooth but does nothing when the other device forbids slow links
- [ ] Relaunching right after quitting can show "FerryBeam is already running" instead of retrying
- [ ] iOS: "Save to Files" does not mark a file as exported, so storage cleanup does not treat it as saved

### Platform deadlines

- [ ] App Store builds must use the iOS 27 SDK from April 2027
- [ ] When targeting Android SDK 37, check whether `ACCESS_LOCAL_NETWORK` is required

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
- [ ] Faster nearby transfer without a network: Wi-Fi Direct, AWDL, Wi-Fi Aware; Bluetooth between Apple devices runs at about 16–17 KB/s
- [ ] iOS: keep transfers running in the background beyond the ~30 s the system allows
- [ ] iPad support
- [ ] Paid subscription that lifts the free relay's speed and file-size limits; the server's registration response would then supply the relay address and limits instead of build-time constants
- [ ] Device attestation or accounts so only real FerryBeam installs can register with the server and use the relay
