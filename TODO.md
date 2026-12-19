# TODO

What has been built, and what is left. Each line is one item; details live in the linked docs or in the code.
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

## Next

### Before public release

- [ ] Run the three-device check on real devices (Mac, iPhone, Android): pair all three, send text and files, pair over Bluetooth only, remove and re-pair, remove each other and re-pair, clear data and re-pair
- [ ] App Store: answer export compliance (`ITSAppUsesNonExemptEncryption`), fill in the privacy questionnaire, add privacy policy and support URLs, screenshots, review notes and a demo video
- [ ] iOS: replace the default Flutter launch image
- [ ] Google Play: decide whether to publish there; if so, enroll the existing signing key as the upload key
- [ ] Android: keep an offline backup of the release signing key; configure signing on the Windows build machine
- [ ] Android background push: create a Firebase project and add FCM to the app (the server already supports it)
- [ ] Windows: obtain a code-signing certificate and store accounts; build an installer or MSIX package (none exists yet)
- [ ] macOS: set up Developer ID signing and notarization for distribution outside the App Store (changing the signing certificate makes the stored key-encryption key unreadable, so devices must re-pair)
- [ ] Mac App Store: decide whether to list there; it requires App Sandbox, and the macOS app is deliberately not sandboxed today (the core reads and writes files by path across restarts)
- [ ] Android: when targeting SDK 37, check whether `ACCESS_LOCAL_NETWORK` is required
- [ ] Exercise FCM against real Google once Android push exists (APNs and FCM senders are otherwise tested only against mocks)
- [ ] Translate the CLI's human-readable output and error messages to English (they are Chinese today)
- [ ] Remove personal test-device IDs and machine paths from scripts before the repository goes public (`app/tool/android_followup.ps1`, `ble_e2e.ps1`, `ble_pair.ps1`, `e2e_mac_android.py`, `e2e_ios.py`, `scripts/env.sh`, `scripts/env.ps1`, `scripts/dev-firewall.ps1`)
- [ ] Have the server's registration response provide the official relay address and the shared-relay file-size cap, instead of core constants
- [ ] Align the Rust crate version (0.1.0) with the app version (1.0.0)
- [ ] Update the macOS/iOS end-to-end scripts (`app/tool/e2e_mac_android.py`, `app/tool/e2e_ios.py`) to the current CLI output and run them
- [ ] Measure on the official service: relay rate limit in practice, file transfer through the official relay, address discovery on UDP 7842
- [ ] Test slow-link rules on real devices: ask above the size limit on Bluetooth and relay, "never" on Bluetooth, the 100 MiB shared-relay cap (needs a test-hook option for the size limit and a local relay)
- [ ] Walk through the manual UI checklist on each platform: scan to pair, drag and drop, tray/menu bar, paste, sharing from other apps, notifications, image viewer, storage page, copy image to other apps

### Known issues

Membership:

- [ ] A device's "I left" notice is sent once and not retried; if a member is offline and the server is unreachable, it learns late
- [ ] Roster changes learned from another device are not forwarded to members that are offline
- [ ] When devices are connected only over Bluetooth, a leaving device may not reach its old members in time (unconfirmed)
- [ ] Removed devices stay Bluetooth candidates, so two nearby devices keep timing out handshakes and use battery (not measured)
- [ ] A removed device stays registered with the server and can keep using the official relay until it learns it was removed

Bluetooth:

- [ ] Bluetooth-only pairing failed 6 times in a row on Android ↔ Windows; a bad link's 10 s identify timeout plus 30 s backoff exceeds the 30 s join deadline
- [ ] Re-test the scan-in-windows power saving on Android and iOS/macOS; Windows `scan:false` is not yet compiled or tested on Windows
- [ ] Mac ↔ iPhone Bluetooth runs at about 16–17 KB/s, a third of Android ↔ Windows; cause unknown
- [ ] Idle link drops and reconnects about every 30 s (seen once)
- [ ] Pairing sometimes fails right after force-quitting and relaunching; works again after about 20 s
- [ ] Mac keeps connecting to a stale advertiser every ~30 s when the iPhone app is not running
- [ ] Settings tuned on one device pair only: Windows keeps advertising while it has incoming links, 6 concurrent writes per link on Windows, chunk size taken as the larger of both sides, all timeouts and link quotas
- [ ] Not tested on real devices: dropping the Bluetooth link after 2 min on another path, recovery after turning system Bluetooth off and on, a stranger's device nearby, iPhone in the background, iOS/macOS ↔ Android/Windows
- [ ] Not checked on Apple devices: pairing over Bluetooth only, hot restart; open questions in the Apple Bluetooth code (power-alert option on macOS, when the permission request returns, write-without-response fallback, MTU timing, whether the advertisement carries a name)
- [ ] When the *other* device forbids slow links, "Send now (slower)" is shown over Bluetooth but does nothing

Connections:

- [ ] A text fetched from the mailbox before the receiver knows its author is dropped and deleted from the server; it then arrives only over a direct connection, and the sender's status stays "sent" indefinitely if the two never meet
- [ ] CLI with the local-network-only policy failed to pair with a phone 3 times out of 4 (`pairing_unreachable`)
- [ ] A suspended Windows peer is briefly shown as "relay" before "offline" (seen once)
- [ ] Windows → phone direct transfers occasionally stall for 10–15 s after an "upload aborted" mid-transfer
- [ ] Android on a Wi-Fi without internet plus mobile data may not reach devices on that Wi-Fi (untested)
- [ ] Untested: path stability while phones sleep or use Wi-Fi power saving; heartbeat offline detection on iPhone

App:

- [ ] Typed text is lost when sending fails (the composer is cleared before the send)
- [ ] "Download automatically: Any size" still says larger files need a manual download; the empty first-launch page shows two "Add device" buttons
- [ ] Relaunching immediately after quitting can show "FerryBeam is already running" (`data_dir_locked`) instead of retrying
- [ ] Copied pairing code is not marked sensitive, so the Android 13+ clipboard preview shows it in full
- [ ] iPhone: "local network only" and the server-unreachable notice overpromise, because iOS has no automatic local discovery
- [ ] iPhone: the local network permission prompt appears at first launch rather than when it is first needed
- [ ] iOS share extension: opening the app from the extension is verified only in the simulator; more than 100 attachments are not offered; unsent shares never expire
- [ ] iOS notifications: envelopes over 2250 bytes and roster-only envelopes show a generic "new content" notification
- [ ] iOS: verify stored files still open after an app update (the data container path changes)
- [ ] Tapping a notification to open its conversation is untested on macOS and iOS; the diagnostics page is untested on Android and Windows
- [ ] A modified client on a member device can get around the guard against retractions sent ahead of their target by giving the retraction the target's timestamp (low)
- [ ] App Store builds must use the iOS 27 SDK from April 2027
- [ ] Android asks for notification permission at first launch, against the "no questions on first launch" rule
- [ ] Windows: closing to the tray reporting the window as hidden is unconfirmed (the native side never sends `windowHidden`)
- [ ] macOS: menu items other than the three added by the app are not localized
- [ ] iPhone: the delivery status dialog truncates device names ("Home serv…")
- [ ] iOS: "Save to Files" does not mark a file as exported
- [ ] Android: real `content://` shares, multi-file shares and outbox cleanup are untested on a device
- [ ] Android without a key-encryption key stores the identity key unprotected; decide whether that fallback is acceptable
- [ ] CLI `ticket` reports a fixed `expires_in_secs: 600` instead of the configured ticket lifetime; `ErrorCode::NoSource` is defined but never emitted

Server:

- [ ] Anyone who implements the protocol can register a device and use the relay; limits are per IP, per connection and a total device cap
- [ ] Relay rate limit is per connection, so many keys or connections can add up bandwidth
- [ ] The server's built-in `limits.max_devices` default is 0 (unlimited); only the Compose file sets 500
- [ ] The Compose stack has no IPv6, so no AAAA records can be published
- [ ] Verify graceful shutdown of the server process on SIGTERM

Tests:

- [ ] Intermittent failures: `server_mailbox::allow_list_follows_membership`, `transfer::download_resumes_after_the_receiver_restarts`, `transfer::p3_file_comes_from_another_recipient_when_the_author_is_away`, `pairing_sync::mdns_finds_peers_again_on_the_local_network` (macOS only), `lifecycle::uploads_are_visible_on_the_sending_side`
- [ ] Check that phase 2 of `app/tool/e2e_windows.ps1` really sends while the peer is offline

### Ideas

- [ ] "Leave this group / start over as a new device" in Settings (the core already supports leaving)
- [ ] Paste screenshots and images from the clipboard (Mac ⌘V with image data, iOS)
- [ ] Keep QR codes as the main pairing path; move copy/paste of the text code to a secondary entry and hide the raw `ferrybeam:pair:` string
- [ ] While waiting for approval, say "Select Allow on <device>" (needs a "waiting for approval" stage from the core)
- [ ] Clickable links in messages; one-tap copy for verification codes
- [ ] Show the device ID only on the device detail page, not on the "This device" card
- [ ] iOS-style tab bar on iPhone
- [ ] Mac menu bar and Dock: unread badge, "Send clipboard", drop files on the menu bar icon
- [ ] Fast nearby transfer without a network: Wi-Fi Direct (Android ↔ Windows), AWDL (Apple ↔ Apple), Wi-Fi Aware (iPhone ↔ Android)
- [ ] In-app preview for text, PDF and video
- [ ] Desktop quick send: global shortcut to send the clipboard; "Send to FerryBeam" in Finder and Explorer context menus
- [ ] Remaining-time estimate from a smoothed speed reported by the core
- [ ] Notification actions, such as "Copy" on a received text
- [ ] iPhone local discovery through Bonjour or the multicast entitlement
- [ ] "Scan to reconnect" when offline and a paired device's address has changed
- [ ] Bluetooth: prefer Windows as the initiator; redesign link liveness checks from real-device data
- [ ] Remove the iOS `libc = "=0.2.189"` pin once netdev/netwatch fixes reach iroh
- [ ] Storage: save several files at once, export a folder as a whole, progress for large exports
- [ ] iPad support
- [ ] iOS: keep transfers running in the background beyond the ~30 s of background time the app gets
- [ ] Paid subscription that lifts the free relay's speed and file-size limits
- [ ] Device attestation or accounts so only real FerryBeam installs can register with the server
