# Releasing

This document is for whoever cuts a release: how versions are numbered, how to build and sign the release
packages for each platform, what the stores need, which push credentials the official server must hold, and
the checks every release goes through. Building for development is in
[getting-started.md](getting-started.md); deploying the relay and server is in
[deployment.md](../operations/deployment.md).

Secrets never go into the repository. `.gitignore` already excludes `app/android/key.properties`,
`app/android/app/*.jks`, `**/google-services.json`, `**/service-account*.json`, `**/AuthKey_*.p8`, `.env` and
`deploy/secrets/`. Keep signing keys and push credentials in a password manager or an offline backup, and
copy them onto build machines and the server only where the steps below say.

## Versions

FerryBeam has **one product version**, `X.Y.Z` ([Semantic Versioning](https://semver.org)): the same number in
every app store, in the desktop downloads, in the web version, in `CHANGELOG.md`, on the website's "What's new"
page and in the git tag. Raise `Y` for new features and `Z` for fixes only; `X` stays 1 unless the product
changes fundamentally.

- **Released** means the version has reached users on at least one platform: a store build approved and
  published, a download on the website, or the web version deployed. Until then the version is still being
  prepared and may change.
- **Unreleased changes** go under `## Unreleased` at the top of `CHANGELOG.md`. On release day that heading
  becomes `## X.Y.Z - YYYY-MM-DD`, the entry is copied to the website, and the released commit gets the tag
  `vX.Y.Z`. Every platform's package for that version is built from the tagged commit.
- **Platforms may ship on different days** under the same version (for example while a store review is
  pending). A fix needed on one platform only gets a new patch version that ships on that platform; the others
  skip it.
- **Build numbers** are separate from the version: they count uploads to the stores, only ever increase, and
  never appear in the changelog.
- **The Rust crates** (core, CLI, API, server) carry the product version too, as the workspace version: the CLI
  shows it to its users. The release workflow ships the CLI only when the two are equal.

| What | Where | Rule |
|---|---|---|
| App version and build number | `version: X.Y.Z+N` in `app/pubspec.yaml` | `X.Y.Z` becomes the user-visible version (iOS / macOS `CFBundleShortVersionString`, Android `versionName`, Windows file and product version). `N` becomes the build number (`CFBundleVersion`, Android `versionCode`). |
| Rust crates (core, CLI, API, server) | `[workspace.package] version` in the root `Cargo.toml` | Shared by the four crates; shown by `ferrybeam --version` and `ferrybeam-server --version` and in the core's startup log. |

- Increase the build number for **every** upload to a store, even when the version stays the same; App Store
  Connect and Google Play reject a build number they have seen.
- On iOS the app version must equal the version record created in App Store Connect (a record "1.0" accepts
  builds with version `1.0.0`).
- The bridge crate `app/rust` has its own package version, which is not shown anywhere and need not change.

## Release checklist

1. All automated checks pass: Rust tests, clippy and `cargo fmt --check`, the Android cross-check,
   `flutter analyze` and `flutter test`, and the CLI smoke test ([testing.md](testing.md)).
2. The real-device checklist in [testing.md](testing.md#manual-checklist-for-real-devices) passes on the
   release builds.
3. `CHANGELOG.md` has an entry for the version (see [Changelog](#changelog)); on release day it gets its date,
   the commit gets the tag `vX.Y.Z`, and the website's "What's new" page gets the entry.
4. The version and build number are bumped in `app/pubspec.yaml`, and the workspace version in `Cargo.toml` to the
   same version.
5. Release packages are built **without** test hooks and checked (next section).
6. If the server changed, it is deployed before the apps that need it ([deployment.md](../operations/deployment.md)).

## Automated release

The GitHub Actions workflow `.github/workflows/release.yml` builds the release packages and publishes them. It
covers Android (the direct-download APK), the CLI and the web version; the other platforms are built by hand as
described below until their signing is set up in the workflow.

- **Pushing a tag `vX.Y.Z`** builds that tag and publishes it. Before building it checks that the tag equals the
  version in `app/pubspec.yaml` and that `CHANGELOG.md` has a dated `## X.Y.Z - YYYY-MM-DD` entry.
- **Running it by hand** (Actions > Release > Run workflow, or `gh workflow run release.yml -f ref=main`) builds
  any branch or tag and keeps the packages as workflow artifacts for 30 days. It publishes only when `publish`
  is ticked and the ref is a `vX.Y.Z` tag.
- **Republishing** is a manual run with `publish` ticked for a version that is already published
  (`gh workflow run release.yml -f ref=vX.Y.Z -f publish=true`). It rebuilds the tagged commit and replaces that
  version's files. Use it after a failed or partial run, after a fix to the workflow, or to publish a platform
  added to the workflow later. The stable addresses and `latest.json` only move forward, and the web version is
  deployed only from the newest version tag: republishing an older version replaces its own files and nothing
  else. A change to the app itself is a new patch version, not a republish, so that one version number always
  means one content.

Each platform builds in its own job and a final `publish` job uploads whatever built, so a failing platform does
not hold back the others; it can be republished once fixed.

| Platform | Built on | Published as |
|---|---|---|
| Android | Ubuntu | `FerryBeam-X.Y.Z.apk` on the download site |
| CLI | Ubuntu (Linux x64 and arm64, static musl binaries cross-built with `cargo zigbuild`), macOS (one universal binary for Apple silicon and Intel, macOS 12 or later), Windows (x64, C runtime linked in) | `ferrybeam-X.Y.Z-<platform>.tar.gz` (`.zip` on Windows) on the download site; built only when the workspace version equals the app version |
| Web | Ubuntu | Deployed to Cloudflare as the Worker `ferrybeam-web` ([deployment.md](../operations/deployment.md#the-web-version)) |

Checks before anything is published:

- **Android:** package name `app.ferrybeam`, `versionName` equal to the version, no test-hook strings in the Dart
  snapshot of either ABI, Kotlin compiled without hooks, and the signing certificate equal to the FerryBeam
  release key (its SHA-256 digest is `ANDROID_CERT_SHA256` in the workflow). A build without the signing secrets
  is signed with a throwaway debug key, which is fine for a trial run and never published. The APK contains
  64-bit and 32-bit ARM code (`--target-platform android-arm,android-arm64`), which covers phones; x86
  (emulators, some Chromebooks) is left out to keep the download smaller.
- **CLI:** `ferrybeam --version` shows the version (the arm64 Linux binary, which the runner cannot run, is
  checked by its file type).
- **Web:** type check and unit tests, then `deploy/web-cloudflare/make-headers.sh`, which refuses a build that is
  not a production build and writes the response headers.

The CLI is not signed yet; on macOS, a copy downloaded with a browser is quarantined by Gatekeeper until the user
clears it (`xattr -d com.apple.quarantine ferrybeam`), while one fetched with `curl` is not.

No job caches Rust build output: a release is built from clean sources, and the multi-GB target directories would
crowd the small Flutter, Gradle and npm caches out of the repository's 10 GB cache.

### Download site

Packages are served from the Cloudflare R2 bucket `ferrybeam-downloads` on the custom domain
`https://dl.ferrybeam.com`. The workflow writes:

| Key | Contents |
|---|---|
| `releases/X.Y.Z/<file>` and `<file>.sha256` | Every package of that version and its SHA-256 sum; replaced only by republishing |
| `android/FerryBeam.apk` | The newest Android package, downloaded as `FerryBeam-X.Y.Z.apk`. The website's download button links here, so it needs no change per release |
| `cli/ferrybeam-<platform>.tar.gz` (`.zip` for `windows-x64`) | The newest CLI for `linux-x64`, `linux-arm64`, `macos-universal` and `windows-x64`, downloaded under its versioned name |
| `latest.json` | The newest version per platform: `{"android": {"version", "url", "sha256", "size"}, "cli": {"version", "files": {"<platform>": {"url", "sha256", "size"}}}}` |

Everything is cached for five minutes so that a republish reaches every visitor quickly; the files are few and
R2 does not charge for downloads. The bucket holds only release packages; no user content ever goes there.

One-time setup, in the Cloudflare dashboard of the account that hosts `ferrybeam.com`:

1. R2 > Create bucket `ferrybeam-downloads`.
2. The bucket > Settings > Custom Domains > Connect Domain: `dl.ferrybeam.com`.
3. R2 > Manage API tokens > Create Account API token with **Object Read & Write**, limited to that bucket. Note
   the Access Key ID and Secret Access Key (shown once) and the account ID. The token value itself is not needed.

### Secrets

The workflow reads these repository secrets (Settings > Secrets and variables > Actions):

| Secret | Contents |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | The release keystore (`.jks`), base64 |
| `ANDROID_STORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` | The values from `key.properties` |
| `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` | The Cloudflare account ID and the R2 API token |
| `CLOUDFLARE_API_TOKEN` | A Cloudflare account API token with **Workers Scripts: Edit**, for deploying the web version |

Enter them on that page with "New repository secret". The keystore is binary; copy it as base64 with
`base64 -i <keystore>.jks | pbcopy` (macOS) and paste. The workflow writes the keystore to the runner's
temporary directory only for the build step and deletes it afterwards.

## No test hooks in release builds

Release packages are built with plain `flutter build …` commands and **never** with
`--dart-define=FB_TEST_HOOKS=true`. Several guards back this up:

- Android: Gradle gives a hooks build the application ID `app.ferrybeam.dev` and fails the build if
  `app.ferrybeam` would carry hooks. The Kotlin side reads launch options only when
  `BuildConfig.FB_TEST_HOOKS` is true.
- macOS and iOS: a hooks build must be the `dev` flavour (`app.ferrybeam.dev`); Dart refuses to start
  otherwise. The Swift code that passes launch arguments to Dart exists only in the `dev` flavour.
- Windows: the runner reads `FB_TEST_HOOKS` from the Dart defines at build time; without it, `--data-dir`
  cannot bypass the single-instance rule.

Before shipping, confirm that none of the hook-only strings (`FB_TEST`, `auto-accept`, `send-generated`,
`ticket-out`, `test-log`, `TestHooks`, `FakeBackend`) appear in the Dart AOT snapshot of the package:
`lib/arm64-v8a/libapp.so` inside the APK or AAB, `data/app.so` in the Windows output, and
`App.framework/App` inside the macOS or iOS app. The `build_test_hooks*` scripts and the `security` stages of
the phone scripts run this check on their default builds ([testing.md](testing.md#test-hook-builds)).

One build-time option is meant for release builds: `--dart-define=FB_RELAY_MAX_FILE_MB=<n>` sets the largest
file the app sends over the official relay (default 100).

## Android

### Signing

Release builds are signed with one FerryBeam key shared by every build machine, so a package built on one
machine can update one built on another. Debug builds use each machine's own debug key.

- The key is a PKCS12 keystore (`.jks`) kept outside the repository, with an offline backup. **If it is
  lost, existing installations can no longer be updated.**
- On each build machine, create `app/android/key.properties` (git-ignored) with the keys `storeFile`
  (absolute path to the keystore; forward slashes on Windows), `storePassword`, `keyAlias` and `keyPassword`.
  The file is read as UTF-8, so non-ASCII folder names in the path work.
- Without `key.properties`, release builds silently fall back to the machine's debug key. Such a package
  cannot replace one signed with the FerryBeam key (Android refuses an update with a different signature;
  uninstall first).
- Check the signature of a built package with `apksigner verify --print-certs <apk>` (from the SDK's
  build-tools).

### Building

```sh
cd app
flutter build appbundle --release          # Google Play: build/app/outputs/bundle/release/app-release.aab
flutter build apk --release                # direct install: build/app/outputs/flutter-apk/app-release.apk
```

### Google Play

With Play App Signing, Google holds the app signing key and the FerryBeam key above is registered as the
upload key. Upload the AAB to a testing track first, then promote it to production. The store listing and
the Data safety form must reflect that content is end-to-end encrypted and that the official server stores
only encrypted text for a limited time.

### Push (FCM)

Push to Android uses Firebase Cloud Messaging. The server side is implemented: it needs
a Firebase project's service-account JSON file, configured as `push.fcm.service_account_file` on the server
([deployment.md](../operations/deployment.md)). The Android app does not include a Firebase client and
registers no push token; enabling Android push means adding that client with the project's
`google-services.json` (never committed). Without push, Android devices receive mailbox content when the app
next runs.

## Apple platforms

### Apple signing

All Apple targets use automatic signing with the team set as `DEVELOPMENT_TEAM` in the Xcode projects. The
Mac that builds must have Xcode signed in to an account of that team (Xcode > Settings > Accounts).

iOS bundle identifiers, App Groups and capabilities:

| Target | Release (`Runner` scheme) | Test hooks (`dev` scheme) | Entitlements |
|---|---|---|---|
| App | `app.ferrybeam` | `app.ferrybeam.dev` | Push Notifications (`aps-environment`), App Groups |
| Share extension | `app.ferrybeam.ShareExtension` | `app.ferrybeam.dev.ShareExtension` | App Groups |
| Notification service extension | `app.ferrybeam.NotificationService` | `app.ferrybeam.dev.NotificationService` | App Groups |

The App Group is `group.app.ferrybeam` for release targets and `group.app.ferrybeam.dev` for the `dev`
flavour (build setting `FB_APP_GROUP`). The share extension hands files to the app through it, and the
notification extension reads the key it needs to open envelopes from a keychain item in it. The app's own
identity key-encryption key stays in the app's keychain access group (`<TeamID>.app.ferrybeam`).

Because of the App Groups and push, the wildcard development profile is not enough: the six explicit App IDs
and two App Groups must exist in the developer account. Either build each scheme once with automatic signing
and `-allowProvisioningUpdates` (or from Xcode), which registers them, or create them in the developer portal
and link each App ID to its App Group. Development builds install only on devices registered in the team's
profile.

The macOS app (`app.ferrybeam`, `dev` flavour `app.ferrybeam.dev`) has no extensions.

### iOS

The app supports iPhone only (`TARGETED_DEVICE_FAMILY = 1`). A version that ships with iPad support can never
drop it again, so adding iPad later means changing this setting and testing and screenshotting on iPad.

Before submitting:

- **Privacy manifest.** `ios/Runner/PrivacyInfo.xcprivacy` declares no tracking and the required-reason APIs
  FerryBeam's own code uses (file timestamps, disk space, system uptime). When the core or the Swift code
  starts using another such API, check the imported symbols of each binary (`nm -u`) and update the manifest.
  Flutter and the plugins ship their own manifests.
- **Export compliance.** FerryBeam contains its own encryption (QUIC/TLS and end-to-end encryption), not only
  the system's, using standard algorithms only. In App Store Connect the answer is "Standard encryption
  algorithms instead of, or in addition to, using or accessing the encryption within Apple's operating system",
  and the app is not distributed in France, so France stays unticked under Pricing and Availability (France
  requires its own encryption declaration). `Info.plist` sets `ITSAppUsesNonExemptEncryption` to `true`;
  App Store Connect gives no compliance code for this answer, so it may still show the questionnaire for a new
  build. Answer it the same way.
- **Push environment.** Development-signed builds register for the APNs sandbox; App Store builds register for
  production (`aps-environment` becomes `production` in the distribution profile). The official server must
  hold an APNs key that can send to production (see [Push credentials](#push-credentials)).

Build and upload:

```sh
cd app
flutter build ipa --release --export-options-plist <ExportOptions.plist>
```

The export options use method `app-store-connect` and destination `upload`. The first export creates the
distribution certificate and profiles automatically. Alternatively, archive with `flutter build ipa` and
export with `xcodebuild -exportArchive -allowProvisioningUpdates`. When uploading directly, Flutter may exit
with an error after the upload because no local `.ipa` was written; the Xcode distribution log line "Upload
succeeded" is authoritative.

In App Store Connect, the version needs: the App Privacy questionnaire, a privacy policy URL and a support URL,
iPhone screenshots, and review notes. FerryBeam does nothing useful on a single device, so give the reviewer
a short demo video of pairing and sending between two devices, and explain that a second device (any
platform, or the CLI) is needed to try it.

Apple raises the minimum SDK for uploads over time; App Store Connect warns about upcoming requirements on
upload.

### macOS

The macOS app is not sandboxed (the core reads and writes files by path across restarts), so it cannot go to
the Mac App Store; it is distributed directly. Hardened Runtime is on with no exceptions, and Release builds
do not inject `get-task-allow` (`CODE_SIGN_INJECT_BASE_ENTITLEMENTS = NO`).

```sh
cd app
flutter build macos --release     # build/macos/Build/Products/Release/FerryBeam.app (arm64 + x86_64)
```

Public builds are signed with a **Developer ID Application** certificate and notarized
(`xcrun notarytool submit … --wait`, then `xcrun stapler staple`). Sign the first public release with
Developer ID and never change the signing identity afterwards: the identity key-encryption key is kept in the
login keychain with an access list that trusts exactly the app's designated requirement, which includes the
certificate name. An app signed by a different certificate cannot read the item and stops with
`keychain_unavailable`. On a development Mac that switches from a development certificate to Developer ID,
delete the `app.ferrybeam.identity-kek` keychain item and the data directory, then pair again.

## Windows

```powershell
cd app
flutter build windows --release   # build\windows\x64\runner\Release\
```

The output folder (`ferrybeam.exe`, its DLLs and `data\`) is the whole application. The repository has no
installer or Microsoft Store (MSIX) package. Sign `ferrybeam.exe` and the bundled DLLs with an Authenticode
code-signing certificate (`signtool sign /fd sha256 /tr <timestamp-url> /td sha256 …`) so that SmartScreen and
Windows Firewall show the publisher. Direct connections on the local network need inbound access for
`ferrybeam.exe`; Windows Firewall asks the user the first time the app listens.

## CLI and server

The release workflow builds and publishes the CLI ([Automated release](#automated-release)). By hand:

```sh
cargo build --release -p ferrybeam-cli      # target/release/ferrybeam(.exe), one build per OS
```

The server is released as a Docker image together with the official `iroh-relay`; see
[deployment.md](../operations/deployment.md).

## Push credentials

The official server sends push notifications on behalf of devices; the apps only hand it their tokens. The
server needs:

| Service | Credential | Server configuration |
|---|---|---|
| APNs (iPhone) | An APNs authentication key (`.p8`) from the Apple developer account, its Key ID, and the Team ID | `push.apns.key_file`, `push.apns.key_id`, `push.apns.team_id`; `push.apns.bundle_ids` lists the accepted topics (default `app.ferrybeam`, `app.ferrybeam.dev`). One key serves both sandbox and production. |
| FCM (Android) | A Firebase project service-account JSON file | `push.fcm.service_account_file` |

Copy the files onto the server only (never into the repository or an app). Without a configured service the
server skips that kind of push and everything else keeps working. Details are in
[deployment.md](../operations/deployment.md) and [server-api.md](../reference/server-api.md).

## Changelog

Changes collect under `## Unreleased` at the top of `CHANGELOG.md`; on release day that becomes the version and
the date (see [Versions](#versions)). An entry is a few short bullet points in plain words for users — what they
can now do, what works better, what was fixed. Leave out internal
changes (refactoring, tests, build scripts) and technical vocabulary that the app itself avoids. Note
anything users must do, such as pairing their devices again after an incompatible change.

The website (a separate repository, `FerryBeam-Website`) shows the same entries on its "What's new" page and
lists the download links. After a release, copy the new entry into its `src/content/pages/en/changelog.md`, and set
the download `url` of any newly published platform in its `src/data/platforms.ts` (for a platform on the download
site, its stable address such as `https://dl.ferrybeam.com/android/FerryBeam.apk`, set once).
