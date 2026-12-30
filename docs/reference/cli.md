# ferrybeam command-line client

This is the reference for `ferrybeam`, the command-line client in `crates/ferrybeam-cli`. It covers the two ways the
client runs (one-shot commands and a long-running process that other terminals talk to), global flags, every command
with its flags, how devices and items are named, the JSON output of each command, error codes and exit codes, and a
walk-through with two devices on one machine. It is for technical users and for scripts and tests; unlike the app,
the CLI keeps technical terms (relay, direct, mailbox, policy). The client is a thin layer over the core library's
`Node` facade — see [core-api.md](core-api.md) for the underlying semantics.

```sh
cargo build --release -p ferrybeam-cli      # → target/release/ferrybeam (ferrybeam.exe on Windows)
```

The CLI registers as platform `cli`, stores its device key with `PlainKeyProtector` (unencrypted, protected by file
permissions; see [core-api.md §8](core-api.md#8-keyprotector)), enables mDNS and never uses Bluetooth. Human-readable
output and messages are in English and may change; scripts should use `--json`, whose keys and codes are stable.

## 1. Run modes

| Mode | How | Behaviour |
|---|---|---|
| Long-running | `ferrybeam run` | Keeps the device online and prints events as they happen. Commands run in other terminals against the same data directory are forwarded to it over a local channel and executed by its node. Stops on Ctrl-C or `ferrybeam stop`. |
| One-shot | any other command, with no `run` process for that data directory | Starts a temporary node, executes the command, waits for the result to reach the other devices (at most `--sync-timeout` seconds), shuts the node down gracefully and exits. |

Only one process can hold a data directory. A command first looks for a running `run` process and uses it; if there
is none, it starts its own node. If a `run` is just starting (the directory is locked), the command waits up to 5 s
for its channel. Conversely, `run` retries for up to 10 s while a one-shot command holds the directory.

What one-shot commands wait for:

- Messages (`text`, `send`, `delete --everywhere`) wait until every delivery has left `waiting` — the recipient
  confirmed it or it is in the recipient's mailbox (`Node::wait_delivered`). The result's `delivered` field reports it.
- Membership changes (`pair`, `ticket`, `rename`, `remove`) wait until every connected member has this device's current
  roster (`Node::wait_synced`). The result's `synced` field reports it.
- A timeout is not an error: what was sent is stored and goes out the next time this device is online.

Commands that need `run`: `requests`, `accept`, `reject` (join requests exist only in the memory of the process that
holds the node). A one-shot `ticket` instead waits for the pairing itself and answers a join request on the terminal.

**The sender must stay online for files.** `send` does not copy files; recipients read them from this device when they
download. A one-shot `send` therefore stays online after delivery until every recipient has fetched every file (each
delivery `delivered`, which for a file means the recipient holds all of it — fetched from this device or from another
recipient of the same message). It stops earlier when deliveries can no longer progress (`expired`, `cancelled`,
`refused`), when for `--idle-timeout` seconds (default 15) no upload of these files ran and no delivery state changed
(a recipient is offline, downloads manually, or waits for a direct path), or on Ctrl-C; then `all_downloaded` is
`false`. `--linger S` stays online for exactly `S` seconds instead; `--linger 0` exits as soon as the messages are
delivered.

### 1.1 Local channel

The long-running process and the one-shot clients talk over TCP on the loopback interface:

- `run` listens on `127.0.0.1:<random port>` and writes `{"port","token","pid"}` to `<data_dir>/cli-daemon.json`. The
  file is restricted before the token is written (`0600` on Unix; on Windows inherited ACL entries are removed and only
  the current user gets access). The token is 256 random bits, new at every start; the file is removed on exit.
- **Handshake.** A stale discovery file may point at a port now used by another program, so the client first sends
  `{"hello":"<32 random bytes, hex>"}` and requires `{"proof":"<hex>"}` within 3 s, where
  `proof = BLAKE3-keyed(K, "server" || hello)` and `K = BLAKE3-derive-key("ferrybeam cli ipc v1", token)`. Without a
  valid proof it sends nothing else (neither token nor command), deletes the stale file and falls back to a temporary
  node. `run` uses the same check at start to tell a live process (`already_running`) from a leftover file.
- **Request.** One JSON line: `{"token":"…","command":{"cmd":"text","text":["hi"],"to":[]},"sync_timeout":10}`. The
  command object is the parsed command line: `cmd` is the command name, the other keys are its arguments in snake_case.
  Relative paths are made absolute and `text -` is read from stdin by the client before sending.
- **Replies.** JSON lines tagged by `type`: `out` (`{"human","json"}`: an intermediate result), `progress`
  (`{"human"}`: stderr, human mode only), and finally `ok` (`{"output":{"data","human"}}`) or `err`
  (`{"error":{"code","message","exit"}}`).
- The token is compared in constant time. A wrong or missing token, or a first line that is not a hello, gets an
  `unauthorized` error and the connection is closed without running anything.
- If the client disconnects (e.g. Ctrl-C while `download` waits), the command running for it is aborted; a download
  itself continues in the background.

## 2. Global flags and environment

| Flag | Meaning |
|---|---|
| `--data-dir <DIR>` | Data directory; also `FERRYBEAM_DATA_DIR`. Default: `%APPDATA%\FerryBeam\cli` on Windows, otherwise `$XDG_DATA_HOME/ferrybeam` or `~/.local/share/ferrybeam`. Use one directory per simulated device. |
| `--json` | Machine-readable output ([section 4](#4-json-output)). |
| `--sync-timeout <SECS>` | One-shot mode: the longest wait for delivery / roster sync. Default 10. |

| Variable | Effect |
|---|---|
| `FERRYBEAM_NO_OFFICIAL_SERVICES` | Any value other than empty or `0`: never contact FerryBeam's official relay or server. An unset relay setting then means iroh's public relays and an unset server setting means no server; explicit settings still apply. Used by tests and development; set it for every process that starts a node, `run` included. |
| `RUST_LOG` | Enables logging to stderr (e.g. `RUST_LOG=ferrybeam_core=debug`). `run` logs core warnings by default. `ferrybeam_core::QUIET_LOG_DIRECTIVES` is always appended unless the value sets `swarm_discovery` itself. |

The data directory is created owner-only on Unix (`0700`) with the key file `0600`. A database whose layout does not
match this version is not migrated: every command fails with `storage`, and the message gives the directory to delete
before running `init` again and re-pairing.

## 3. Commands

**Naming devices.** Where a command takes a device, give its full ID, a unique ID prefix of at least 4 hex digits, or
its exact name. No match: `not_member` with the list of known devices; several matches (e.g. two devices with the same
name): `usage` with the candidates.

**Naming items.** Item IDs are `<author ID, 64 hex>:<stamp>`, the same on every device involved, or the short form
shown in human output ([3.1](#31-short-item-ids)).

**Recipients.** `text` and `send` without `--to` go to all devices: every other member at the moment of sending (devices
paired later do not get them). `--to <DEVICE>` (repeatable) sends only to those devices; other devices never see the
message. While this device has no other member, sending fails with `no_recipients`.

### Identity and circle

| Command | Description |
|---|---|
| `init [--name N] [--policy default\|offline]` | Creates the device identity. The name defaults to `COMPUTERNAME` / `HOSTNAME` (or the ID prefix); `--policy` sets the initial relay policy. On an initialized directory it only shows the info and ignores the flags. |
| `info` | This device (ID, name, relay, direct addresses), member count, server client status, settings, data directory, whether `run` is active. |
| `devices` | The members with their platform (`windows`, `android`, `linux`, `macos`, `ios`, `cli`, `web`), connection state (`direct`, `relay`, `offline`), and whether they are in sync; the JSON also gives each path's round-trip time (`rtt_ms`). |
| `rename <NAME>` | Renames this device (at most 128 bytes). |
| `remove <DEVICE>` | Removes a device from the circle. Pairing again brings it back. |
| `leave` | Leaves the circle at once: tells the connected members (waiting about 2 s) and the others through their mailboxes; this device then stands alone and keeps its messages. Pairing again rejoins. |

### Pairing

| Command | Description |
|---|---|
| `ticket [--yes] [--timeout S]` | Creates a text pairing code (valid 10 minutes, single use). With `run`: prints the code and returns; if a join request follows, answer it with `requests` / `accept`. One-shot: prints the code, then waits (at most `--timeout`, default 600 s) until a device pairs, asking on the terminal when a request needs an answer (`--yes` accepts automatically), then waits for roster sync. |
| `pair <TICKET>` | Pairs with the device that showed the code. Two devices in different circles end up in one merged circle. If the other device already has other devices with it, its user is asked first. |
| `requests` | Join requests waiting for an answer (needs `run`). There is one only when a device used this device's text code while this device already has other devices. |
| `accept <ID>` / `reject <ID>` | Answers a join request (needs `run`). `accept` returns once the other device confirmed the pairing. |

When users are asked and how merging works: [membership.md](../architecture/membership.md).

### Messages and timeline

| Command | Description |
|---|---|
| `text <TEXT…> [--to DEVICE]…` | Sends a text; several arguments are joined with spaces. A single `-` reads the text from stdin (one trailing newline removed). |
| `send <PATH…> [--to DEVICE]… [--linger S] [--idle-timeout S]` | Sends files or folders (folders recursively, keeping their structure). Shows the hashing progress, then waits as described in [section 1](#1-run-modes). |
| `timeline [--with DEVICE \| --to-all] [--limit N] [--before ID]` | Timeline page, newest first (human output prints it oldest first). Without a scope: every message held here. `--with`: the conversation with one device (messages not sent to all devices that it sent or received; a removed device that still has messages here can be named). `--to-all`: messages sent to all devices. `--limit` 1–500, default 20. Each entry shows its recipients and, for own messages, the delivery state per recipient. |
| `item <ID>` | One item. |
| `delete <ID> [--everywhere]` | Deletes the message on this device only: its download stops and the copy FerryBeam keeps is deleted; it never reappears here; for an own message, undelivered deliveries are cancelled. Other devices keep it. `--everywhere` also sends a retraction to the other devices involved (author and recipients that are members); devices offline now get it later. Any device involved may do this. |

### Files

Received files are stored in `<data_dir>/files/received/<first 16 hex of the author>-<stamp>/<name>`; `item` and
`timeline` show this as `local_path` with `internal: true`. Use `export` or `download --to` to put a copy elsewhere.

| Command | Description |
|---|---|
| `download <ID> [--no-wait] [--allow-relay] [--timeout S] [--to DIR]` | Downloads a file item and waits until it is done, showing progress. `--no-wait` returns at once. `--timeout` limits the wait (default: none). `--to DIR` exports a copy when done (not with `--no-wait`). When a slow link needs consent: `--allow-relay` agrees automatically; otherwise `run` tells you to use `confirm-relay` from another terminal and keeps waiting, and one-shot mode exits with `relay_confirm_needed` (exit code 6). |
| `confirm-relay <ID> [--deny]` | Allows the file to travel over a slow link (relay or Bluetooth; one answer per file covers both). `--deny` waits for a direct path instead. |
| `cancel <ID>` | Cancels a download and deletes the partial file. |
| `export <ID…> --to DIR` | Copies the local files to `DIR`, recreating folder items' relative paths. Existing files are never replaced (a number is added). On macOS and Windows, copies of received files carry the system's "downloaded from the internet" mark. The copy inside FerryBeam stays. |
| `storage` | Space used: received files, files handed over for sending, how much of both was exported, partial downloads, the whole data directory, free space; warns above 5 GiB or below 10 % free. |
| `cleanup (--older-than-days N \| --exported \| --all) [--dry-run]` | Deletes copies FerryBeam keeps; timeline entries stay and received files can be downloaded again. `--older-than-days` and `--exported` combine (both must hold); with neither, `--all` is required. Files being transferred and own files a recipient may still fetch are kept. `--dry-run` only counts. |
| `delete-stored <ID…>` | Deletes the kept copies of these items, keeping the entries; not limited by "a recipient may still fetch it". Files being transferred are skipped. |

How files travel and what the slow-link rules are: [file-transfer.md](../architecture/file-transfer.md).

### Settings and process control

| Command | Description |
|---|---|
| `plan` | Shows whether a FerryBeam Plus plan covers this device, until when, and the file size it allows over the official relay if it sets one. A one-shot `plan` first asks the server (at most `--sync-timeout` seconds) and shows the last known plan when there is no answer. |
| `redeem <CODE>` | Redeems an activation code and shows the resulting plan. It covers every device of the circle; the others learn it from the server. |
| `settings` | Shows the settings. |
| `set [--relay-policy P] [--slow-files F] [--auto-download-limit SIZE] [--relay R] [--server-url URL]` | Changes settings; prints the saved result. |
| `run` | Long-running mode. |
| `stop` | Asks the running process to exit gracefully. |

Values for `set`:

| Flag | Values |
|---|---|
| `--relay-policy` | `default` (servers are used) or `offline` (no server or relay is ever contacted). |
| `--slow-files` | A size: files above it ask before using a slow link (default `10M`); `unlimited` (or `none`): never ask; `never`: file bytes only on a direct path. |
| `--auto-download-limit` | A size up to which files download automatically; `none` / `unlimited`: no limit; `0`: everything manual. |
| `--relay` | `official` (the default; not stored), `iroh-public`, or a self-hosted relay URL `https://…`. The chosen relay is used without fallback. |
| `--server-url` | `scheme://host[:port]`; `official` or empty: the official server (the default; not stored). `info` shows the server in use. |

Sizes are a byte count with an optional `K`, `M` or `G` suffix (powers of 1024; `KB`, `KiB` and so on are accepted).

### 3.1 Short item IDs

The stamp in an item ID is the author's hybrid logical clock (send time in Unix ms in the upper 48 bits, a counter for
messages within the same millisecond in the lower 16), about 18 decimal digits. Human output shows a short form,
accepted back by every command that takes an item ID:

```
<first 8 hex of the author>:<last 7 digits of the send time in ms>[.<counter>]
3f9a0c12:0797073        the 2nd and 3rd message of that millisecond (files of one send): 3f9a0c12:0797073.1, .2
```

- A short ID matches when the author ID starts with the hex before the colon (any length) and the send time ends with
  the digits after it, with the same counter (0 when omitted). More than 13 digits after the colon are compared as the
  whole stamp, so `<prefix>:<full stamp>` also works. A full ID is used directly.
- Short IDs are matched against the newest 10 000 messages held here. No match: `not_found`; several: `usage` with up to
  10 candidates — use the full ID or a longer prefix or code.
- The 7 millisecond digits repeat every 10 000 s (about 2.8 hours), so two messages of one author share a short code
  with negligible probability. The plain decimal tail of the stamp is not used because it repeats every 15.6 s.

## 4. JSON output

- **Success:** stdout carries exactly one JSON object (shapes below), exit code 0.
- **Failure:** stdout carries `{"error":{"code":"…","message":"…"}}` and the exit code is non-zero. `code` is stable
  snake_case; `message` is for people (a summary plus the core's detail) — do not parse it.
- **Multi-line commands** (one object per line, the result last): `run`; one-shot `ticket` (first
  `{"ticket","expires_in_secs"}`, then the result); `send` (first the core's `send_preparing` events, at the start, at
  most every 0.5 s, and at the end, then the result).
- Progress text goes to stderr in human mode only.
- Nested core types (`DeviceInfo`, `Circle`, `Member`, `Settings`, `ServerStatus`, `Plan`, `StorageUsage`,
  `CleanupReport`, `TimelineItem`, `PairingRequestInfo`, `Event`) have the core's JSON shapes; see
  [core-api.md §4](core-api.md#4-data-types) and [§6](core-api.md#6-events).
- `delivered` (messages): `true` — no delivery is `waiting` any more; `false` — the wait timed out with messages still
  waiting (they stay queued); `null` — no wait (handled by `run`, a local-only `delete`, or a `delete --everywhere` with
  nobody else to tell).
- `synced` (membership changes): `true` — every connected member has this device's roster; `false` — not confirmed in
  time (it syncs on the next connection); `null` — no wait (handled by `run`, or no other member).

| Command | JSON result |
|---|---|
| `init` | As `info`, plus `"created": bool` (whether the identity was created now). |
| `info` | `{"device": DeviceInfo, "member_count", "server": ServerStatus, "settings": Settings, "data_dir", "daemon": bool}` |
| `devices` | `Circle`: `{"members": [Member]}` |
| `rename` | `{"name", "synced"}` |
| `remove` | `{"removed": DeviceId, "synced"}` |
| `leave` | `{"member_count"}` (1 afterwards) |
| `ticket` (with `run`) | `{"ticket", "expires_in_secs"}` |
| `ticket` (one-shot, last line) | `{"ticket", "request": {"request_id","device","name","platform"} \| null, "accepted": bool, "synced": bool \| null, "paired": {"device","name"} \| null}`. `request` is `null` when nobody was asked; `paired` is `null` after a refusal. |
| `pair` | `{"circle": Circle, "synced"}` |
| `requests` | `{"requests": [PairingRequestInfo]}` |
| `accept` / `reject` | `{"request_id", "accepted": bool}` |
| `text` | `{"id": ItemId, "delivered"}` |
| `send` | `{"ids": [ItemId], "items": [TimelineItem], "total_bytes", "delivered", "all_downloaded": bool \| null}`. `items` is read after the wait, with final delivery states. `all_downloaded` is `null` when not waited for (`run`, `--linger`). |
| `timeline` | `{"items": [TimelineItem], "next_before": ItemId \| null}` — a non-null `next_before` means there may be older items; pass it to `--before`. |
| `item` | `TimelineItem` |
| `delete` | `{"id", "everywhere": bool, "delivered"}` |
| `download` | `{"item": TimelineItem, "elapsed_secs", "resumed_from"}` (`resumed_from`: approximate bytes present at the start), plus `"exported": path` with `--to`. |
| `confirm-relay` | `{"id", "allow": bool}` |
| `cancel` | `{"id"}` |
| `export` | `{"exported": [{"id", "path"}]}` in argument order |
| `storage` | `StorageUsage` |
| `cleanup` | `{"dry_run": bool, "report": CleanupReport}` |
| `delete-stored` | `{"report": CleanupReport}` |
| `plan` / `redeem` | `{"plan": Plan \| null}` (never `null` for `redeem`) |
| `settings` / `set` | `Settings` (`set` returns the saved values) |
| `stop` | `{"stopped": true}` |
| `run` | First `{"event":"started","device": DeviceInfo,"port","pid"}`, then one core `Event` per line, finally `{"event":"stopped"}`. In human mode `run` prints one line per event: new and deleted items, delivery state changes of own messages, member, connection and plan changes, pairing, download and upload progress (about every 2 s per transfer), errors. |

## 5. Errors and exit codes

All core error codes ([core-api.md §7](core-api.md#7-errors)) pass through unchanged — for example `no_recipients`
(no other member yet), `not_member` (a `--to` device is not a member), `invalid_code` (`redeem`), `too_large`,
`insufficient_space`. A failed download reports the item's own `error_code`. The CLI adds:

| Code | Meaning | Exit |
|---|---|---|
| `usage` | Malformed argument (item ID, size, policy …), or an ambiguous short ID or device name (candidates in `message`). | 2 |
| `not_initialized` | The data directory has no identity yet; run `init`. | 4 |
| `needs_daemon` | `requests`, `accept`, `reject` need `run`. | 2 |
| `not_running` | `stop` without a running process. | 1 |
| `already_running` | `run` while another `run` holds the directory. | 5 |
| `unauthorized` | The local channel refused the token. | 5 |
| `channel` | The local channel could not be set up or broke. | 5 |
| `timeout` | `ticket` or `download --timeout` waited too long. | 3 |
| `relay_confirm_needed` | One-shot `download` needs consent for a slow link. | 6 |
| `canceled` | The download being waited for was cancelled. | 1 |
| `failed` | A download failed without a more specific code. | 1 |

| Exit code | Meaning |
|---|---|
| 0 | Success. |
| 1 | The operation failed (core errors not listed below). |
| 2 | Usage or argument error, including clap parse errors, `invalid_argument` and `invalid_ticket`. |
| 3 | A wait timed out. |
| 4 | Not initialized. |
| 5 | Local channel problem, or the data directory is held by another process (`data_dir_locked`). |
| 6 | The user has to decide something (slow-link consent). |

## 6. Example: two devices on one machine

Each simulated device gets its own data directory. Setting `FERRYBEAM_NO_OFFICIAL_SERVICES=1` keeps the test away from
the official services; the two instances find each other through mDNS on the local machine.

```sh
export FERRYBEAM_NO_OFFICIAL_SERVICES=1
ferrybeam --data-dir ./a init --name desktop
ferrybeam --data-dir ./b init --name laptop

ferrybeam --data-dir ./a run                         # terminal 1: keep "desktop" online
ferrybeam --data-dir ./a ticket                      # terminal 2: prints ferrybeam:pair:…
ferrybeam --data-dir ./b pair 'ferrybeam:pair:…'     # terminal 3: completes at once while "desktop" is alone
ferrybeam --data-dir ./a requests                    # only if "desktop" already had other devices
ferrybeam --data-dir ./a accept 1

ferrybeam --data-dir ./b text hello                  # one-shot: to all devices, waits for delivery
ferrybeam --data-dir ./b text --to desktop just for you
echo "from stdin" | ferrybeam --data-dir ./b text -
ferrybeam --data-dir ./a timeline
ferrybeam --data-dir ./a timeline --with laptop
ferrybeam --data-dir ./b send ./photos               # stays online until "desktop" fetched every file
ferrybeam --data-dir ./a download 3f9a0c12:0797073 --to ~/Desktop
ferrybeam --data-dir ./a delete 3f9a0c12:0797073                 # this device only
ferrybeam --data-dir ./a delete 3f9a0c12:0797073 --everywhere    # every device involved
ferrybeam --data-dir ./a --json timeline --limit 5
ferrybeam --data-dir ./a stop
```

Without `run`, `ticket` in terminal 2 itself stays online until the pairing completes. The automated end-to-end
scenarios built on these commands (`crates/ferrybeam-cli/smoke/smoke.py`) are described in
[testing.md](../development/testing.md).

## 7. Limitations

- One-shot `send` judges idleness only by this device's uploads and delivery changes. A recipient that fetches a file
  from another recipient makes no visible progress here; if that takes longer than `--idle-timeout`, the sender exits
  first (`all_downloaded: false`) and learns of the completion on its next connection.
- `download`'s `resumed_from` is approximate (the first progress event, or the stored progress).
- The local channel has no per-command concurrency limit: commands from several clients run in parallel in `run`.
- `send` attributes hashing progress to the first `send_id` seen after the call; two sends started at almost the same
  moment through one `run` process may show each other's progress.
- Short item IDs are matched only among the newest 10 000 messages.
