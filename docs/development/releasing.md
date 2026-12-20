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

Versions are `X.Y.Z` ([Semantic Versioning](https://semver.org)): raise `Y` for new features and `Z` for fixes
only; `X` stays 1 unless the product changes fundamentally.

- **Each platform has its own published version**: Android, iPhone, Mac, Windows, Linux x64, Linux arm64, the
  CLI and the web version.
  The version is chosen when a platform is published and only ever goes up on that platform. A change that
  concerns one platform ships on that platform alone; the others keep their version.
- **Prefer one version line.** Take the next version from the same sequence for every platform and let a
  platform skip the versions it does not need (iPhone at 1.0.2 while Android stays at 1.0.1, then both move to
  1.0.3). Users who compare the version on their phone and their computer can then tell which is newer.
- **Released** means the version has reached users on that platform: a store build approved and published, a
  download on the download site, or the web version deployed.
- **Traceability.** The release workflow records the source commit of every publish on the download site
  (`releases/X.Y.Z/<platform>.json`, and the platform's entry in `latest.json`). Each released version also gets a
  git tag `<platform>-vX.Y.Z` (`android`, `ios`, `macos`, `windows`, `linux`, `linux-arm64`, `cli`, `web`) on its commit, made by hand: the
  workflow does not tag, and its run summary lists the `git tag` commands for what it published. A version, once
  released on a platform, always means the same source on that platform: a change to the app is a new version, not
  a republish.
- **Build numbers** are separate from the version: they count uploads to the stores, only ever increase, and never
  appear in the changelog. The release workflow derives Android's `versionCode` from the version
  (`X*1000000 + Y*1000 + Z`), which keeps it increasing. For iPhone it uses the workflow's run number, since App
  Store Connect needs a new build number for every upload, including another build of the same version.

| What | Where | Rule |
|---|---|---|
| App version and build number | `version: X.Y.Z+N` in `app/pubspec.yaml` | Used by builds made by hand. `X.Y.Z` becomes the user-visible version (iOS / macOS `CFBundleShortVersionString`, Android `versionName`, Windows file and product version) and `N` the build number (`CFBundleVersion`, Android `versionCode`). The release workflow passes its own version and build number instead (`--build-name`, `--build-number`). |
| Version shown in the app (Settings > About) | `appVersionFallback` in `app/lib/version.dart` | Must equal `X.Y.Z` of the pubspec version (a test checks it); builds made by hand show it. The release workflow passes `--dart-define=FERRYBEAM_VERSION=X.Y.Z` with every `flutter build`, which takes its place. |
| Rust crates (core, CLI, API, server) | `[workspace.package] version` in the root `Cargo.toml` | Shared by the four crates; shown by `ferrybeam-server --version` and in the core's startup log. `ferrybeam --version` shows `FERRYBEAM_VERSION` when the build sets it (the release workflow does), else this version. |
| Web version | `version` in `web/package.json` | Shown under Settings, About. A build whose environment sets `FERRYBEAM_VERSION` shows that instead (`web/vite.config.ts`). |

- Increase the build number for **every** upload to a store, even when the version stays the same; App Store
  Connect and Google Play reject a build number they have seen.
- On iOS the app version must equal the version record created in App Store Connect (a record "1.0" accepts
  builds with version `1.0.0`).
- The bridge crate `app/rust` has its own package version, which is not shown anywhere and need not change.

## Release checklist

1. All automated checks pass: Rust tests, clippy and `cargo fmt --check`, the Android cross-check,
   `flutter analyze` and `flutter test`, and the CLI smoke test ([testing.md](testing.md)).
2. The real-device checklist in [testing.md](testing.md#manual-checklist-for-real-devices) passes on the
   release builds, for the steps the release changed.
3. `CHANGELOG.md` has a dated entry for the version, saying which platforms a change concerns when it is not all
   of them, and so do its translations in `docs/changelog/` (see [Changelog](#changelog)); the website's "What's
   new" page gets the entry.
4. Release packages are built **without** test hooks and checked (next section); the release workflow does both.
5. If the server changed, it is deployed before the apps that need it ([deployment.md](../operations/deployment.md)).
6. The [releases](https://github.com/n0-computer/iroh/releases) and
   [security advisories](https://github.com/n0-computer/iroh/security/advisories) of iroh since the pinned version have
   been looked at; a fix that concerns FerryBeam is taken in before the release. Only the newest minor version of iroh
   gets fixes.

## Automated release

The GitHub Actions workflow `.github/workflows/release.yml` builds release packages and publishes them: Android
(the direct-download APK, plus the App Bundle for Google Play), iPhone (uploaded to App Store Connect), Mac (a notarized disk image), Windows (an
installer), Linux (three packages for each of x86-64 and arm64), the CLI and the web version.

It runs only by hand: Actions > Release > Run workflow, or

```sh
gh workflow run release.yml -f version=1.0.2 -f ref=main -f android=true -f ios=true -f macos=true -f windows=true -f linux=true -f linux-arm64=true -f cli=true -f web=true -f publish=true
```

| Input | Meaning |
|---|---|
| `version` | The version to release, `X.Y.Z`; written into the packages |
| `ref` | Branch, tag or commit to build (default `main`); resolved to one commit for the whole run |
| `android`, `ios`, `macos`, `windows`, `linux`, `linux-arm64`, `cli`, `web` | The platforms to build; any combination. `linux` is the Linux app for x86-64, `linux-arm64` the one for 64-bit ARM |
| `publish` | Publish what built. Without it the run only builds, and the packages stay available as workflow artifacts for 30 days |
| `urgency` | How strongly the apps ask people to update (default `normal`): `normal` is the usual reminder, `important` marks the update as important for older copies, `required` makes older copies stop sending until they update. It applies to the app platforms this run publishes ([Update manifest](#update-manifest)) |

Before building, a publishing run checks that `CHANGELOG.md` at that commit has a dated `## X.Y.Z - YYYY-MM-DD`
entry, that the entry gives usable release notes (`.github/scripts/release_notes.py`, see
[Update manifest](#update-manifest)), that an `urgency` other than `normal` comes with at least one app
platform, and that no selected platform would go back to a lower version. Publishing a platform at the version it
already has is a **republish**: it replaces that version's files, for example after a failed run or a fix to the
workflow.

Each platform builds in its own job and a final `publish` job publishes whatever built, so a failing platform
does not hold back the others; the run still ends in failure and names it. Publishing runs one at a time.

The web version is deployed by its own job, `web-deploy`, before the publish job, which then only records its
version. Deploying runs Cloudflare's `wrangler`, which installs packages from npm; in a job of its own that code
never runs on the machine that holds the key signing `latest.json` ([Update manifest](#update-manifest)) or the
download site's credentials. The publish job runs none but the workflow's own scripts.

Packages travel from the build jobs to the publish job as workflow artifacts, and any job of a run can replace an
artifact under the same name. The Android, Mac, Windows and web jobs therefore report the ID of the artifact they
uploaded (the Linux job one per architecture), and the publish and `web-deploy` jobs download by that ID: a replacement has another ID, so each
platform's package is the one its own build job made, whatever code ran in the other jobs. The CLI's archives
are still fetched by name. `web-deploy` also runs with a repository token that opens nothing.

| Platform | Built on | Published as |
|---|---|---|
| Android | Ubuntu | `FerryBeam-X.Y.Z.apk` on the download site. The App Bundle `FerryBeam-X.Y.Z.aab` is the workflow artifact `android-play`, uploaded to Play Console by hand ([Google Play](#google-play)) |
| iPhone | macOS | Uploaded to App Store Connect with the run number as build number; it appears in TestFlight, and a Linux job answers its export-compliance question once it is processed. Submitting it for review stays manual ([iOS](#ios)) |
| Mac | macOS | `FerryBeam-X.Y.Z.dmg` on the download site: one app for Apple silicon and Intel, signed with Developer ID and notarized ([macOS](#macos)); the app's update feed names it ([Mac update feed](#mac-update-feed)) |
| Windows | Windows (x64), on a Dev Drive | `FerryBeam-X.Y.Z-Setup.exe` and `FerryBeam-X.Y.Z-portable.zip` on the download site ([Windows](#windows)) |
| Linux | Ubuntu x64 and Ubuntu arm64 (`ubuntu-24.04-arm`), each building natively inside the image of `app/tool/linux/Dockerfile` (Ubuntu 22.04, the oldest system the app runs on) | `FerryBeam-X.Y.Z-linux-x64.deb`, `.rpm` and `.tar.gz`, and the same three as `linux-arm64`, on the download site ([Linux](#linux)) |
| CLI | Ubuntu (Linux x64 and arm64, static musl binaries cross-built with `cargo zigbuild`), macOS (one universal binary for Apple silicon and Intel, macOS 12 or later), Windows (x64, C runtime linked in) | `ferrybeam-X.Y.Z-<platform>.tar.gz` (`.zip` on Windows) on the download site |
| Web | Ubuntu | Deployed to Cloudflare as the Worker `ferrybeam-web` ([deployment.md](../operations/deployment.md#the-web-version)) |

Checks before anything is published:

- **Android:** package name `app.ferrybeam`, `versionName` equal to the version, no test-hook strings in the Dart
  snapshot of either ABI, Kotlin compiled without hooks, and the signing certificate equal to the FerryBeam
  release key (its SHA-256 digest is `ANDROID_CERT_SHA256` in the workflow). A build without the signing secrets
  is signed with a throwaway debug key, which is fine for a trial run and never published. The APK contains
  64-bit and 32-bit ARM code (`--target-platform android-arm,android-arm64`), which covers phones; x86
  (emulators, some Chromebooks) is left out to keep the download smaller. The app's Gradle build limits
  native code, plugins' own libraries included, to the ABIs given by `--target-platform`, and the check fails
  on any other ABI: a
  partial `lib/x86_64` would make such a device pick it and crash for want of Flutter's library, instead of
  running the ARM code. The App Bundle is built from the same
  configuration with the same flags and gets the same hook and certificate checks; its package name and
  versions are not read back (the bundle's manifest is in a format `aapt2` cannot dump) and follow from the APK
  check.
- **iPhone:** bundle identifier `app.ferrybeam`, version and build number, both extensions present, no
  test-hook strings in `App.framework`; then the signed package: the app and both extensions signed for
  distribution by the FerryBeam team with the release App Group, and push set to production. A build without the
  App Store secrets is not signed, which is fine for a trial run and never uploaded.
- **Mac:** bundle identifier `app.ferrybeam` and version, every binary built for both `arm64` and `x86_64`, no
  test-hook strings in `App.framework`; the updater's settings in `Info.plist`: `SUPublicEDKey` is the raw
  public key of `crates/ferrybeam-api/update-signing.pub.pem` at the built commit, `SUFeedURL` is the download
  site's `macos/appcast.xml`, `SURequireSignedFeed` and `SUVerifyUpdateBeforeExtraction` are true,
  `SUSignedFeedFailureExpirationInterval` is 0, and `SUEnableAutomaticChecks` is false; signed
  with the FerryBeam team's Developer ID with a secure timestamp, Hardened Runtime and no `get-task-allow`, the
  nested code included (`codesign --verify --deep --strict`); the disk image signed too and accepted by Apple's
  notary service. A build without the Developer ID secrets gets an ad-hoc signature and is never published.
- **Windows:** `ferrybeam.exe` carries the version, no test-hook strings in `data\app.so`, every Visual C++ runtime
  DLL that the program or a DLL next to it imports is bundled, and the installer is tried on the runner: a silent
  install into a scratch folder (files, Start menu shortcut, the version in the Apps list), then a silent uninstall
  that must remove the app and its Apps list entry. The app itself is not started there, since it would register a
  device with the official server. The portable zip must contain the app's main files in its `FerryBeam` folder.
- **Linux**, for each architecture on a runner of that architecture: the image's Flutter and Rust are the
  workflow's versions; the bundle carries the version, is `app.ferrybeam` and has no test-hook strings in
  `lib/libapp.so` (`package_linux.sh` checks the same again, and that the program is built for the
  architecture); the `.deb` is installed on the runner (Ubuntu 24.04): its architecture, version, the `package` file, the desktop file
  (`desktop-file-validate`), the icon, no missing library of the program `ferrybeam` (`ldd`), and neither
  `/opt/ferrybeam` nor the desktop file left after removal; the `.rpm` is installed in a `fedora:latest`
  container of the runner's architecture: its architecture, version, the `package` file, the desktop file present, no missing library of the program
  (`ldd`), and no `/opt/ferrybeam` left after removal. `ldd` is not run on the libraries the program opens at
  run time (`lib/libferrybeam_bridge.so`, `lib/libapp.so`). The `.tar.gz` holds one `FerryBeam` folder with
  the app's main files. The app itself is not started.
- **CLI:** `ferrybeam --version` shows the version (the arm64 Linux binary, which the runner cannot run, is
  checked by its file type).
- **Web:** type check and unit tests, then `deploy/web-cloudflare/make-headers.sh`, which refuses a build that is
  not a production build and writes the response headers. The hosting files come from the workflow's own commit,
  so an older commit can be deployed too.

Neither the Windows installer nor the CLI is code-signed yet. Windows SmartScreen shows "Windows protected your PC"
for a downloaded installer until the user selects More info > Run anyway (the website's install help says so). The
CLI is not signed either; on macOS, a copy downloaded with a browser is quarantined by Gatekeeper until the user
clears it (`xattr -d com.apple.quarantine ferrybeam`), while one fetched with `curl` is not.

No job caches Rust build output: a release is built from clean sources, and the multi-GB target directories would
crowd the small Flutter, Gradle and npm caches out of the repository's 10 GB cache.

### Download site

Packages are served from the Cloudflare R2 bucket `ferrybeam-downloads` on the custom domain
`https://dl.ferrybeam.com`. The workflow writes:

| Key | Contents |
|---|---|
| `releases/X.Y.Z/<file>` and `<file>.sha256` | Every package of that version and its SHA-256 sum; replaced only by republishing |
| `releases/X.Y.Z/<platform>.json` | The publish record: platform, version, source commit and time (also written for the web version), and the package's address, hash and size. It holds no release notes or thresholds; those are only in `latest.json`. The site is public and the source is not, so a record names neither the repository nor the workflow run; the run is found from the commit and the time |
| `android/FerryBeam.apk` | The newest Android package, downloaded as `FerryBeam-X.Y.Z.apk`. The website's download button links here, so it needs no change per release |
| `windows/FerryBeam-Setup.exe`, `windows/FerryBeam-portable.zip` | The newest Windows installer and portable zip, downloaded as `FerryBeam-X.Y.Z-Setup.exe` and `FerryBeam-X.Y.Z-portable.zip`. The website's two Windows buttons link here |
| `macos/FerryBeam.dmg` | The newest Mac disk image, downloaded as `FerryBeam-X.Y.Z.dmg` |
| `linux/FerryBeam.deb`, `linux/FerryBeam.rpm`, `linux/FerryBeam-linux-x64.tar.gz` | The newest Linux packages for x86-64, downloaded as `FerryBeam-X.Y.Z-linux-x64.deb`, `.rpm` and `.tar.gz`. One publish record, `releases/X.Y.Z/linux.json`, covers the three (the `.deb`, with `rpm` and `tar` nested) |
| `linux/FerryBeam-arm64.deb`, `linux/FerryBeam-arm64.rpm`, `linux/FerryBeam-linux-arm64.tar.gz` | The same for arm64, downloaded as `FerryBeam-X.Y.Z-linux-arm64.deb`, `.rpm` and `.tar.gz`, with the publish record `releases/X.Y.Z/linux-arm64.json` |
| `macos/appcast.xml` | The Mac app's update feed: the newest Mac version and its disk image under `releases/X.Y.Z/`, signed ([Mac update feed](#mac-update-feed)) |
| `cli/ferrybeam-<platform>.tar.gz` (`.zip` for `windows-x64`) | The newest CLI for `linux-x64`, `linux-arm64`, `macos-universal` and `windows-x64`, downloaded under its versioned name |
| `latest.json` | The published version per platform with its record, signed ([Update manifest](#update-manifest)): `{"signed": "<text>", "signature": "<base64>"}`, where the text is `{"android": {"version", "commit", "published", "url", "sha256", "size"}, "ios": {…, "build"}, "macos": {…same keys as android}, "windows": {…same keys for the installer, "portable": {"url", "sha256", "size"}}, "linux": {…same keys as android, for the x86-64 `.deb`}, "linux-rpm": {…}, "linux-tar": {…}, "linux-arm64": {…for the arm64 `.deb`}, "linux-arm64-rpm": {…}, "linux-arm64-tar": {…}, "cli": {…, "files": {"<platform>": {"url", "sha256", "size"}}}, "web": {…, "url"}}`. The entries of the apps (`android`, `ios`, `macos`, `windows`, `linux`, `linux-rpm`, `linux-tar`, `linux-arm64`, `linux-arm64-rpm`, `linux-arm64-tar`) also carry `"notes": "<key>"` and may carry `"important_below": "X.Y.Z"` and `"required_below": "X.Y.Z"`; those of the CLI and the web version do not. Beside the entries, `"notes": {"<key>": {"en": "<text>"}}` holds the release notes those keys name. The Linux packages are entries of their own because a copy updates to the kind of package it was installed from, for the architecture it was built for; an app reads only its own entry and the notes that entry names, and ignores the other entries and any key it does not know |

Everything is cached for five minutes so that a republish reaches every visitor quickly; the files are few and
R2 does not charge for downloads. The bucket holds only release packages; no user content ever goes there.

One-time setup, in the Cloudflare dashboard of the account that hosts `ferrybeam.com`:

1. R2 > Create bucket `ferrybeam-downloads`.
2. The bucket > Settings > Custom Domains > Connect Domain: `dl.ferrybeam.com`.
3. R2 > Manage API tokens > Create Account API token with **Object Read & Write**, limited to that bucket. Note
   the Access Key ID and Secret Access Key (shown once) and the account ID. The token value itself is not needed.

### Update manifest

`https://dl.ferrybeam.com/latest.json` is both the record of what is published and what the apps read when they
look for a newer version ([app.md](app.md#updates)). It is one JSON object, `{"signed": "<text>", "signature":
"<base64>"}`: `signed` is the versions per platform and their release notes as JSON text (the table above), and
`signature` is an Ed25519 signature over the bytes of that text. An app uses it only when the signature verifies
with the public key it was built with, `crates/ferrybeam-api/update-signing.pub.pem`; it then reads its platform's
entry: `version`, `url`, `sha256` and `size`, and the three keys below, with the notes its key names. The iPhone
app takes the version from the App Store and only the three keys from its entry (`ferrybeam_api::update`). Apps
ignore keys they do not know, so a key added here does not disturb an installed app.

An app's entry says more about its version:

| Key | Meaning |
|---|---|
| `notes` | What the entry's `version` brings, as a key of the notes table below. A key the table does not have means no notes |
| `important_below` | `X.Y.Z`: copies older than this version are told that the update is important |
| `required_below` | `X.Y.Z`: copies older than this version must update; until then they do not send |

Both thresholds are plain `X.Y.Z` (three numbers, no leading zeros), never above the entry's own `version`;
absent means none. They are versions rather than a mark on one release, so they keep their meaning when a later,
ordinary release replaces the entry.

The notes themselves stand once, in the object `notes` beside the entries, so that platforms with the same version
share one copy:

```json
{
  "windows": {"version": "1.3.0", "notes": "1.3.0", …},
  "android": {"version": "1.3.0", "notes": "1.3.0", …},
  "macos": {"version": "1.3.0", "notes": "1.3.0-macos", …},
  "notes": {
    "1.3.0": {"en": "• …", "zh": "• …"},
    "1.3.0-macos": {"en": "• …"}
  }
}
```

A key is any text. The workflow uses the version; a platform whose notes differ names a key of its own, such as
`1.3.0-macos`, which is set by hand
([Changing thresholds or notes without a release](#changing-thresholds-or-notes-without-a-release)). Under each key
stands the text per language code; the app shows its own language's, else the English one. A text is plain UTF-8 of
at most 16384 bytes with no line break at the end: one line per changelog item, each starting with `• ` (U+2022 and
a space), lines separated by `\n`. No Markdown. The whole signed file must stay within the 262144 bytes the apps
read; the publish job stops before uploading a larger one.

Publishing an app platform writes the texts under the version's key, keeps languages already there that the run does
not have, and points the platform's entry at that key. Notes that no entry names any more are dropped.

The texts come from the version's entry in `CHANGELOG.md` (English) and in each `docs/changelog/<language>.md` at
the built commit ([Changelog](#changelog)): `.github/scripts/release_notes.py` turns an entry into the text above
(the lines of one item joined with single spaces, backticks dropped, a link `[text](address)` reduced to its text).
It fails when the English entry is missing; when any entry appears twice, has no items, contains a control
character or comes out longer than 16384 bytes; when a `.md` file in `docs/changelog/` is not named after a
language code; and with more than 16 languages or 120000 bytes of JSON in all. A language that does not have the
version is left out with a warning on the run, and so its readers get the English notes; another number of items
than in English is a warning too. The prepare job runs the script, so a release that fails stops before anything is
built, and hands the texts to the publish job; the script comes from the workflow's own commit. Its tests run with
`python3 .github/scripts/test_release_notes.py`.

The thresholds follow the `urgency` input, for each app entry the run publishes:

| `urgency` | `important_below` | `required_below` |
|---|---|---|
| `normal` | carried over from the entry it replaces | carried over |
| `important` | this version | carried over |
| `required` | this version | this version |

A carried-over value that is not a plain `X.Y.Z`, or that is above the new version, is dropped. So a threshold
stays in force through later releases until someone removes it by hand
([Changing thresholds or notes without a release](#changing-thresholds-or-notes-without-a-release)). A platform that was
selected but failed to build gets no threshold from the run; publishing it later needs the same `urgency` again.

The release workflow treats the file the same way as the apps. To publish, it downloads `latest.json`, verifies the
signature with that public key, replaces the entries of the platforms of this run, signs the result and uploads it
after the packages. A new entry holds only what the run itself knows or what the verified file already held: the
version it was started with, the address it uploads the package to, the hash and size of the package it built,
the key of its release notes, and the thresholds above. Before signing, every package address
must be under `releases/<that entry's version>/`. A `latest.json` that is missing, unsigned or changed stops the
publish job before it writes anything, so whoever can write to the download site can neither announce a version
to the apps nor get one signed at the next release: both take the signing key.

Before anything else the publish job checks that the secret `UPDATE_SIGNING_KEY` is the private half of the
public key at the workflow's commit, and it verifies each signature it makes.

**The signing key** is one Ed25519 key for all versions:

```sh
openssl genpkey -algorithm ed25519 -out update-signing.pem                       # private: secret + offline backup
openssl pkey -in update-signing.pem -pubout -out crates/ferrybeam-api/update-signing.pub.pem
gh secret set UPDATE_SIGNING_KEY < update-signing.pem
```

Keep an offline backup of the private key. Apps trust only the public key they were built with: if the key is
lost, installed apps stop seeing updates until their users install a newer version by hand. Replacing the key
has no procedure yet: a new public key reaches installed apps only through a version that the old key still
announces, and the workflow's key check accepts one key.

**Signing by hand.** The workflow never signs a file it cannot verify, so the first signed `latest.json`, and a
replacement for one that was deleted or changed on the site, is made by a person who has the private key and has
read the text being signed:

```sh
# versions.json: the text to sign, e.g. the unsigned file of a site that has never had a signed one,
# or `jq -j .signed` of the last good latest.json
openssl pkeyutl -sign -inkey update-signing.pem -rawin -in versions.json -out versions.sig     # OpenSSL 3
jq -n --rawfile signed versions.json --arg signature "$(base64 -w0 versions.sig)" \
  '{signed: $signed, signature: $signature}' > latest.json
```

Upload it as `latest.json` to the bucket (Cloudflare dashboard, R2, `ferrybeam-downloads`, or
`wrangler r2 object put ferrybeam-downloads/latest.json --file latest.json --content-type application/json --remote`).
A workflow from before the signed form must not publish afterwards: it would write the entries next to
`signed` and the apps would keep reading the old text.

#### Changing thresholds or notes without a release

To mark the current release important or required after it was published, to take back a threshold set by mistake,
or to give a platform or a language notes of its own, edit the signed text by hand and sign it again, as in
[Signing by hand](#update-manifest). Do it while no release run is publishing, since that run would replace the
file with its own. Start from the file on the site and check its signature first:

```sh
curl -sSf https://dl.ferrybeam.com/latest.json -o latest.current.json
jq -j .signed latest.current.json > versions.json
jq -r .signature latest.current.json | base64 -d > versions.sig
openssl pkeyutl -verify -pubin -inkey crates/ferrybeam-api/update-signing.pub.pem -rawin -in versions.json -sigfile versions.sig
```

Edit with `jq`, one of these (or several in a row):

```sh
# Copies of the Mac app older than 1.3.0 are told the update is important:
jq '.macos.important_below = "1.3.0"' versions.json > versions.new.json
# Copies of every app older than 1.3.0 must update (entries that are not there are left out):
jq 'with_entries(if (.key | IN("android", "ios", "macos", "windows", "linux", "linux-rpm", "linux-tar",
      "linux-arm64", "linux-arm64-rpm", "linux-arm64-tar"))
      then .value += {important_below: "1.3.0", required_below: "1.3.0"} else . end)' versions.json > versions.new.json
# Take back a threshold set by mistake, for one entry or for all of them:
jq 'del(.macos.required_below)' versions.json > versions.new.json
jq 'map_values(if type == "object" then del(.important_below, .required_below) else . end)' versions.json > versions.new.json
# Add the notes of 1.3.0 in another language, for every platform that names them:
jq '.notes["1.3.0"].zh = "• …\n• …"' versions.json > versions.new.json
# Give the Mac app notes of its own:
jq '.notes["1.3.0-macos"] = {en: "• …\n• …"} | .macos.notes = "1.3.0-macos"' versions.json > versions.new.json
```

A threshold is a plain `X.Y.Z` and never above that entry's `version`; check the result with
`diff versions.json versions.new.json` before signing it. Then sign, verify and upload as above:

```sh
openssl pkeyutl -sign -inkey update-signing.pem -rawin -in versions.new.json -out versions.new.sig
openssl pkeyutl -verify -pubin -inkey crates/ferrybeam-api/update-signing.pub.pem -rawin -in versions.new.json -sigfile versions.new.sig
jq -n --rawfile signed versions.new.json --arg signature "$(base64 -w0 versions.new.sig)" \
  '{signed: $signed, signature: $signature}' > latest.json
```

The apps see the change at their next check once the file's five-minute cache has expired. The next release
carries the thresholds over unless its `urgency` sets them, and points the platforms it publishes back at the
version's own key; the Mac update feed is not affected.

### Mac update feed

`https://dl.ferrybeam.com/macos/appcast.xml` is what the Mac app's updater, Sparkle, reads when the user clicks
"Update". Whether a newer version exists is decided by `latest.json`; Sparkle then reads the feed,
downloads the disk image, checks it, replaces the app and opens it again ([app.md](app.md#updates)).

The feed is RSS 2.0 with one item, the newest published Mac version: `sparkle:version` is the build number,
which Sparkle compares with the installed app's `CFBundleVersion`; `sparkle:shortVersionString` is the version
`X.Y.Z`; `sparkle:minimumSystemVersion` is the app's `LSMinimumSystemVersion`; and the enclosure is
`releases/X.Y.Z/FerryBeam-X.Y.Z.dmg` with its size and `sparkle:edSignature`, an Ed25519 signature over the bytes
of the disk image. The item has a `<description sparkle:format="plain-text" xml:lang="…">` per language with the
version's notes, the same texts as the `notes` of `latest.json` ([Update manifest](#update-manifest)); Sparkle's
update window shows the one that fits the Mac's language. Chinese is `zh-Hans` and `zh-Hant` here, as in the app's
`Info.plist`.
With `sparkle:format="plain-text"` (Sparkle 2.4 and later) Sparkle puts the text in a plain text view,
not a web view, so nothing in it is read as HTML or runs as script; the workflow escapes `&`, `<` and `>` for XML
so that the text cannot become markup in the feed either. The feed has no release notes link. The feed is signed
too: it ends with

```
<!-- sparkle-signatures:
edSignature: <base64 Ed25519 signature over every byte before this block>
length: <the number of those bytes>
-->
```

Both signatures are made with `UPDATE_SIGNING_KEY`, the key that signs `latest.json`. The app carries its public
half as `SUPublicEDKey` (the raw 32-byte key of `crates/ferrybeam-api/update-signing.pub.pem`, base64) and sets
`SURequireSignedFeed`, `SUSignedFeedFailureExpirationInterval` (0) and `SUVerifyUpdateBeforeExtraction`, so
Sparkle refuses a feed whose signature does not verify, however long it has failed, and a disk image whose
signature does not verify before it opens the image; the one exception Sparkle keeps is in
[security.md](../architecture/security.md#app-updates). The macOS job checks these settings in the built app.
If the key is lost, Sparkle updates nothing, as the apps then see no update at all
([Update manifest](#update-manifest)).

The publish job writes the feed for every Mac publish, from the build number and minimum macOS that the macOS
job read from the built app and the notes the prepare job made, and verifies both signatures with the public key before the upload. Uploads go in
this order: the disk image, the feed, then `latest.json`, so the feed names the new version before
`latest.json` makes the apps offer it. If the feed cannot be written, signed or uploaded, the publish stops
there: the Mac is not recorded and `latest.json` is not written.

### Secrets

The workflow reads these repository secrets (Settings > Secrets and variables > Actions):

| Secret | Contents |
|---|---|
| `ANDROID_KEYSTORE_BASE64` | The release keystore (`.jks`), base64 |
| `ANDROID_STORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD` | The values from `key.properties` |
| `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` | The Cloudflare account ID and the R2 API token |
| `UPDATE_SIGNING_KEY` | The Ed25519 private key that signs the update manifest and the Mac update feed, as PEM text ([Update manifest](#update-manifest), [Mac update feed](#mac-update-feed)) |
| `CLOUDFLARE_API_TOKEN` | A Cloudflare account API token with **Workers Scripts: Edit**, for deploying the web version |
| `APP_STORE_CONNECT_ISSUER_ID`, `APP_STORE_CONNECT_KEY_ID`, `APP_STORE_CONNECT_PRIVATE_KEY` | An App Store Connect API key with the **App Manager** role (App Store Connect > Users and Access > Integrations > App Store Connect API > Team Keys): the issuer ID, the key ID and the whole downloaded `AuthKey_<key ID>.p8` file as text. Used for iPhone signing files and the upload, and to notarize the Mac app and ask for the result |
| `APPLE_DISTRIBUTION_CERT_KEY` | An RSA private key for the iPhone distribution certificate, as text: `ssh-keygen -t rsa -b 2048 -m PEM -N '' -f ferrybeam-distribution.key`. The first run creates an Apple Distribution certificate for it; later runs find that certificate again. A new key means a new certificate (a team may have only a few) |
| `MACOS_DEVELOPER_ID_P12_BASE64`, `MACOS_DEVELOPER_ID_P12_PASSWORD` | The **Developer ID Application** certificate with its private key, exported from Keychain Access as `.p12` with a password, base64; and that password. Only the Account Holder can create one (Xcode > Settings > Accounts > Manage Certificates > + > Developer ID Application). Keep a backup; a replacement must be a Developer ID Application certificate of the same team ([macOS](#macos)) |

Enter them on that page with "New repository secret". The keystore and the `.p12` are binary; copy them as
base64 with `base64 -i <file> | pbcopy` (macOS) and paste. The workflow writes key files to the runner's
temporary directory only for the steps that need them and deletes them afterwards.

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

The FerryBeam key above is both Play's app signing key (handed to Play App Signing once, at the first upload)
and the upload key, so builds installed from Play and the APK from the download site carry the same
certificate and update each other. Upload the App Bundle from the workflow artifact `android-play` to a
testing track first, then promote the same release to production. Account setup, the signing step, the store
listing and every Play Console declaration are in [google-play-listing.md](google-play-listing.md).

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
  requires its own encryption declaration). `Info.plist` does not set `ITSAppUsesNonExemptEncryption`: set to
  `true` it must come with `ITSEncryptionExportComplianceCode`, a code App Store Connect gives only for an
  uploaded export document, and an upload without one is rejected (error 90592). So every build needs the
  answer instead. The release workflow gives it (job `ios-compliance`, on a Linux runner): once App Store Connect
  has processed the build, `.github/scripts/appstoreconnect.py` sets the build's `usesNonExemptEncryption` and
  reads the build again, for up to a minute, until it shows the answer. No
  app encryption declaration is attached: with these answers (no proprietary cryptography, standard
  third-party cryptography, not on the French store) none is needed, and App Store Connect refuses to create
  one. If App Store Connect refuses the answer, or the build never shows it, the job does not fail the run; a
  warning and a line in the run's summary say to answer by hand. For such a build, or one uploaded by hand, answer
  the questionnaire in App Store Connect (TestFlight, the build, Manage) the same way.
  The job sees a build only once App Store Connect's API lists it, which can be later than TestFlight shows it.
  When the build has not been ready for five minutes, a warning says that it can be answered by hand meanwhile;
  the job then finds it answered. The job's log shows what App Store Connect returned: the app's newest builds
  while this one is missing, the build's attributes once it is processed, and the answer to the request.
- **Push environment.** Development-signed builds register for the APNs sandbox; App Store builds register for
  production (`aps-environment` becomes `production` in the distribution profile). The official server must
  hold an APNs key that can send to production (see [Push credentials](#push-credentials)).

Build and upload: the release workflow does both (`ios`, see [Automated release](#automated-release)). It uses
the Codemagic CLI tools, as Flutter's iOS deployment guide does: they fetch or create the App Store profiles of the
app and both extensions through the App Store Connect API, switch the Xcode project to them for that build, and
upload the package. By hand:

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

Public builds are signed with a **Developer ID Application** certificate and notarized: Apple's notary service
scans the upload and records a ticket, without which Gatekeeper refuses to open a downloaded app. The release
workflow builds with an ad-hoc signature, signs the nested code and then the app with Developer ID (`codesign`,
inside out, each piece on its own and never with `--deep`, as Sparkle's documentation asks for its helpers):
frameworks, XPC services, helper apps, dylibs, and executables that sit directly in a framework's
`Versions/<X>/` folder beside the framework's own binary (Sparkle's `Autoupdate`). Sparkle's `Downloader.xpc`
keeps its entitlements (`--preserve-metadata=entitlements`). It then packages the app as a disk image with a
link to Applications, signs the image and submits it once (`xcrun notarytool submit` without `--wait`); that one
submission covers the app inside. The macOS runner stops there. The job `macos-notary`, on a Linux runner at a tenth of the cost per minute, asks the notary service's web
API every 30 seconds for at most an hour; the disk image is published only once Apple accepts it. Notarizing
usually takes minutes; the first submission of a new certificate took most of an hour. The image is not stapled
(stapling needs a Mac), so Gatekeeper looks the ticket up online the first time a user opens it, which a user who
has just downloaded it can do.

The identity key-encryption key is kept in the login keychain with an access list that trusts exactly the app's
designated requirement. For a Developer ID build that requirement names the bundle identifier, Developer ID and
the team (`codesign -d -r- FerryBeam.app` shows `certificate leaf[subject.OU] = "365SB2575S"`), not one
certificate, so another Developer ID Application certificate of the same team, such as a renewal or a
replacement for a lost one, keeps working. That follows from the requirement; it has not been tried with an actual
second certificate. A development build's requirement names its certificate (`certificate leaf[subject.CN]`), so
moving between a development build and a Developer ID build locks the key out and the app stops with
`keychain_unavailable`. On a development Mac that switches, delete the `app.ferrybeam.identity-kek` keychain item
and the data directory, then pair again.

## Windows

```powershell
cd app
flutter build windows --release   # build\windows\x64\runner\Release\
```

The output folder (`ferrybeam.exe`, its DLLs and `data\`) is the whole application. Flutter and the Rust bridge
link the Visual C++ runtime dynamically, so a package for users also carries the runtime DLLs
(`VC\Redist\MSVC\<version>\x64\Microsoft.VC14x.CRT\*.dll` from the Visual Studio installation) next to
`ferrybeam.exe`; a fresh Windows may not have them.

Users get an installer made with [Inno Setup 6](https://jrsoftware.org/isinfo.php) from
`app/windows/installer/ferrybeam.iss`; the release workflow builds it (`ISCC.exe` comes with the GitHub Windows
runner). By hand, after copying the runtime DLLs into the output folder:

```powershell
iscc /DAppVersion=1.0.2 /DSourceDir=<full path of the Release folder> /DOutputDir=dist app\windows\installer\ferrybeam.iss
```

The installer asks nothing and needs no administrator rights:

- It installs for the current user into `%LOCALAPPDATA%\Programs\FerryBeam`, with a Start menu shortcut and, on the
  first install only, a desktop shortcut, and opens the app at the end. Its language follows Windows (English,
  Simplified Chinese, Traditional Chinese or Japanese, the app's languages; the Chinese messages are copies of Inno
  Setup's unofficial translations in `app/windows/installer/`).
- A newer installer finds the installed app by the `AppId` GUID in the script (never change it), stops the running
  app from that folder (matched by path, since the CLI is also called `ferrybeam.exe`), replaces the files and
  keeps the folder, so "Start with Windows" keeps working.
- The app updates itself with the same installer: it downloads it, checks it against the update manifest and
  starts it with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /RELAUNCH=1`. A silent install shows nothing and
  opens the app at the end only when `/RELAUNCH=1` is given.
- Uninstalling (Settings > Apps) stops the app, removes the folder and the "Start with Windows" entry, then asks
  whether to delete the data directory too (`%LOCALAPPDATA%\FerryBeam`: identity, pairings, messages, received
  files). The default answer is No, which keeps it, so a reinstall is still the same device with its pairings. A
  silent uninstall (`/VERYSILENT`) never asks and keeps the data.

The **portable zip** holds the same files in a `FerryBeam` folder, for users who would rather not install: unzip and
run `ferrybeam.exe`. It uses the same data directory as the installed app, so both are the same device; the
single-instance rule keeps them from running at once. "Start with Windows" points at wherever the folder was when it
was turned on.

The workflow builds on a Dev Drive (a ReFS volume made for builds, in a dynamic VHD mounted at `dd`); if one cannot
be created it builds on the normal disk.

There is no Microsoft Store (MSIX) package. Neither the installer nor the app is code-signed yet: SmartScreen warns
about a downloaded installer, and Windows Firewall shows no publisher. Signing means an Authenticode certificate and
`signtool sign /fd sha256 /tr <timestamp-url> /td sha256 …` on `ferrybeam.exe`, the bundled DLLs and the installer
(Inno Setup's `SignTool` setting signs the installer and its uninstaller). Direct connections on the local network
need inbound access for `ferrybeam.exe`; Windows Firewall asks the user the first time the app listens.

## Linux

The Linux job builds in the image of `app/tool/linux/Dockerfile` and makes the packages with
`app/tool/package_linux.sh` ([platform-notes.md](platform-notes.md#linux) describes them): a `.deb` for
Ubuntu, Debian and their relatives, an `.rpm` for Fedora and openSUSE, and a `.tar.gz` for everything else,
each for x86-64 (`linux-x64`) and for 64-bit ARM (`linux-arm64`). The two are platforms of their own, selected
by the inputs `linux` and `linux-arm64`: each is built natively on a GitHub runner of its architecture
(`ubuntu-24.04`, `ubuntu-24.04-arm`) and published on its own, so when one fails the other is still published
and the run names the failed one. None is signed and there is no package repository: users download a package from the website
and install it with the system's own installer, and the app later offers the download of a newer one of the
same kind ([app.md](app.md#updates)).

- The Dockerfile pins Flutter and Rust itself; the job fails when they differ from the workflow's
  `FLUTTER_VERSION` and `RUST_VERSION`, so a version change touches both files.
- The image is built anew on every run from `ubuntu:22.04`, the distribution's current packages, rustup and
  Flutter: the SDK archive on x86-64, and on arm64, for which Flutter publishes no archive, the version's git
  tag from GitHub, after which the Flutter tool downloads the Dart SDK for arm64; a release therefore depends on those downloads being available. None of them is
  pinned to a checksum or an image digest: whoever controls Docker Hub's image or those download addresses
  could change what goes into the Linux packages, whose hashes the publish job then signs. The Linux job
  holds no secrets and cannot touch other platforms' entries.
- The `.rpm` check runs in `fedora:latest`: a Fedora release that drops a library the app needs stops the
  Linux release until the dependency list is corrected, which is the point of the check.
- The `.rpm`'s `License` tag is the workspace's (`Apache-2.0`, as in the root `Cargo.toml`).
- The website's download page links the three `linux/` addresses above and says what each is for; its
  install help names the commands (`sudo apt install ./<file>.deb`, `sudo dnf install ./<file>.rpm`) and that
  the tray icon needs the AppIndicator extension on stock GNOME.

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

`docs/changelog/` has the translations, one file per language named after its code in lower case (`zh.md`,
`zh-hant.md`, `ja.md`), in the same form as `CHANGELOG.md`: the same headings, `## Unreleased` included, and the
same items in the same order. They are written together with the English entry. The release workflow picks up every
file there, so a new language needs only its file. Keep an item on one line in languages written without spaces: a
line break becomes a space in the app.

The website (a separate repository, `FerryBeam-Website`) shows the same entries on its "What's new" page and
lists the download links. After a release, copy the new entry into its `src/content/pages/en/changelog.md`, and set
the download `url` of any newly published platform in its `src/data/platforms.ts` (for a platform on the download
site, its stable address such as `https://dl.ferrybeam.com/android/FerryBeam.apk`, set once).
