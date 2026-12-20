# FerryBeam

FerryBeam shares text and files between one person's own devices and picks the connection by itself:
LAN, hole-punched direct connection, rate-limited relay, or Bluetooth LE when there is no network.
Project name FerryBeam, app ID `app.ferrybeam`, current version 1.0.0. Intended for public release; the
China market is out of scope for now.

When reporting, give the conclusion first and explain technical terms.

## Where things are

| Document | Contents |
|---|---|
| `TODO.md` | Completed milestones and open work (before release / known issues / ideas). Read before starting; update when a phase ends |
| `CHANGELOG.md` | User-facing release notes, also used for the app stores. Short, non-technical |
| `docs/changelog/` | Translations of `CHANGELOG.md`, one file per language (`zh.md`, `zh-hant.md`, `ja.md`); the apps show them with an update |
| `docs/README.md` | Index of all documentation |
| `docs/architecture/` | Overview, connectivity, membership (device roster), messaging, file transfer, Bluetooth, security, wire protocol |
| `docs/reference/` | Core library `Node` API, CLI, server HTTP API |
| `docs/development/` | Getting started, the Flutter app, platform notes, testing, releasing |
| `docs/operations/deployment.md` | Deploying the official relay and server |

Docs describe the current design only, in English, with no history ("we moved from A to B", dates, commit hashes,
who decided). History lives in git. Changing a design means rewriting the relevant doc to the new state.
Changing the Bluetooth contract between core and native code means updating `docs/architecture/bluetooth.md` first.

## Layout

```
crates/ferrybeam-core     core library: identity, device roster, messaging, file transfer, connection policy,
                          server client, Bluetooth transport, storage (SQLite)
crates/ferrybeam-cli      the `ferrybeam` CLI; smoke/smoke.py is the end-to-end smoke test
crates/ferrybeam-api      server HTTP types, request signing, async client (no iroh dependency)
crates/ferrybeam-server   server: device registration, text mailbox, push, wake, relay admission callback (axum + SQLite)
crates/ferrybeam-web      the core as WebAssembly for a browser worker (web device: relay only); build.sh -> web/core-pkg
web/                      the web version's page (Vite + TypeScript + Preact) and the page's side of its backend
app/                      Flutter app; app/rust is the flutter_rust_bridge layer and is NOT in the root workspace
deploy/                   Dockerfile, docker-compose (iroh-relay + ferrybeam-server + domain-routing front proxy); web-cloudflare/ hosts the web version
scripts/                  environment loading scripts for dev machines
.claude/agents/           agent definitions: engineer, helper, reviewer (see "How we work")
```

Stack: Rust + iroh 1.7 (QUIC dialed by device public key, automatic hole punching and relay fallback);
Flutter + flutter_rust_bridge 2.x; the relay is the official `iroh-relay`.
The UI calls only the core library's `Node` facade and never touches the network or the database. The core
library is shared by every platform and the CLI. The app works on a LAN without any official service.

## Product principles

- **The server is a light intermediary.** The official relay forwards ciphertext at limited speed; the mailbox
  stores only encrypted text, never files. Any design that makes official servers carry file traffic or storage
  needs the user's approval first.
- **Users know nothing about computers.** Every setting has one default and the default is the best choice;
  the app picks the transport itself; no choices on first launch. Words like "relay", "direct", "offline",
  "ticket" never appear on main screens; technical options live under "Advanced settings". The CLI is for
  technical users and may use the terms.
- **Business model.** The free official relay is limited in speed (enforced by the server) and file size
  (enforced by the app); a paid subscription may lift the limits later. Accounts and subscriptions are not
  implemented, but the architecture must leave room for them.
- **Membership.** A normal user's normal operation must succeed the first time. Security guarantees only two
  things: a removed (lost) device gets no new content unless paired again, and a stranger without a pairing code
  cannot join. Content is always end-to-end encrypted. We do not defend against an attacker holding a device key
  who forges history; rosters may then diverge. Every new rule must answer: "could this make a normal operation
  fail, wait, or require re-pairing?" If yes, don't add it.
- **Security in proportion.** Security must not get in the way of normal use. Actively defend only against common
  problems and high risks. Rare, special-condition or minor risks are not coded around: list them for the user
  (how rare, what fixing would cost in usability) and act only with approval.
  Run an independent security review when a change touches something sensitive (crypto, keys and identity,
  pairing/admission, externally exposed interfaces); ask the user when unsure; ordinary changes need none.
  **Never fix review findings directly**: list them for the user with impact and cost; the user picks.
- **Existing users' data survives updates.** Version 1.0.0 is released. A change must never make an installed
  user lose data, reinstall or pair again. Database layout, settings files and file locations change only by
  adding to them, or with a migration that runs by itself on the first start after the update. Wire formats stay
  compatible with released versions. Say in the pull request what an existing install goes through.
- Desktop apps are native Flutter builds; no Electron.
- git: every change goes on a branch and reaches `main` through a pull request that the owner merges. Never
  commit or push to `main` directly, never merge a pull request or turn on auto-merge. One pull request per
  independent piece of work. The repository is public: commit messages, branch names, pull request titles and
  descriptions, and code review comments are written in English. A pull request that fixes something users
  see gets the label `bug`; one that adds or improves something they see gets `enhancement`; others get none.

## How we work

- The lead (main session) splits the work, re-runs tests independently to check results, commits and opens the
  pull request. Test results from an agent's report must be re-run; anything not re-run is marked "engineer
  report" in the summary, the commit message and the pull request.
- Who does what goes by difficulty. Quality comes before token cost; when unsure, pick the higher tier. The
  agents are defined in `.claude/agents/`; each definition sets its model, its tools and its standing
  instructions. No definition uses Haiku or Fable.
  - **Lead (the main session, on Fable)**: design and judgment, and writing the core code itself. Core means:
    device roster and pairing, keys and encryption, request signing, wire format, database layout and
    migrations, sync. In connection policy, file transfer and the core side of Bluetooth the lead writes changes
    to the main logic and hands the rest to `engineer`. The split follows what a change touches: in one feature
    the lead writes the core part and agents write UI, bridge, tests and docs, all in the same pull request.
    The lead also makes small changes itself in files it has already read.
  - **`engineer`** (the default): any implementation with some complexity, investigation, research, and the
    complex part of follow-the-pattern or mechanical work.
  - **`helper`**: only simple, clearly specified work. If its result needs a second fix, the task goes to
    `engineer`.
  - **`reviewer`**: independent code review and security review. It has no edit tools.
  - When `engineer` has not solved a problem after two rounds, the lead takes over the diagnosis.
- Author and reviewer differ. Code the lead wrote is reviewed by `reviewer`. The lead reads the whole diff of
  every pull request before opening it, line by line where it touches crypto, keys, pairing or the wire format.
- Each module has an owner; an agent only edits directories it owns. Parallel agents get their own
  `CARGO_TARGET_DIR` at the repo root (`target-*`) to avoid lock waits, but each takes 2–14 GB: at most 2–3 at a
  time, deleted when the phase ends, together with end-to-end test working directories.
- Sporadic failures seen in the past are not release blockers: a passing real-device regression is a pass. Don't
  chase an old failure that didn't reproduce unless it happens again.
- Test only what a change touched, plus the automated tests that run by themselves. No full regression by
  people or agents, not even per release; ask the owner for a real-device check only for the one or two steps
  a change touched that no automated test can see.
- Don't write iroh code from memory: the API changed a lot after 1.0. Check docs.rs and the sources in the cargo
  registry.
- User-facing builds must not contain externally triggerable debug entry points. Test hooks and debug launch
  parameters are behind the compile-time flag `FB_TEST_HOOKS`, off by default.
- When a wire format, database layout or public interface changes, say so in the commit message and the relevant
  doc, and have the dependents follow up.
- User-visible changes get a line in `CHANGELOG.md` under `## Unreleased`, in its group `### New and improved` or
  `### Fixed`, and the same line translated in every file of `docs/changelog/`; versions, the release steps and
  the changelog rules are in `docs/development/releasing.md`.

## Common commands

The full list, per-platform toolchains and test scripts are in `docs/development/getting-started.md` and
`docs/development/testing.md`.

```
# Rust: tests, lint, format (repo root)
cargo test -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo clippy --all-targets -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo fmt --check

# Core library Android cross-check (needs Android NDK and cargo-ndk)
cargo ndk -t arm64-v8a check -p ferrybeam-core

# CLI smoke test (python3 on macOS / Linux)
cargo build --release -p ferrybeam-cli
python crates/ferrybeam-cli/smoke/smoke.py

# Web version (in web/; Node 20+; build:core needs the wasm toolchain, see getting-started.md)
npm run typecheck && npm test
npm run build:core && npm run build:e2e   # production build for users: npm run build

# App (in app/)
flutter analyze
flutter test
flutter build windows | apk | ios | macos | linux   # linux from Windows/Mac: app/tool/linux_docker.sh

# Local server stack (needs Docker)
docker compose -f deploy/dev/docker-compose.yml up --build
```
