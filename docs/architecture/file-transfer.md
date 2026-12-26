# File transfer and file storage

This document describes how files move between devices and where they are kept: how a file send is
represented, the download and upload states, the pull protocol with resume, the rules for slow links (relay and
Bluetooth), where received files are stored inside the app and how that storage is cleaned up, and the safety
measures for names and contents that come from another device. It is for contributors working on the core
library and the apps. Method signatures are in [core-api.md](../reference/core-api.md); how messages (including
file entries) are delivered is in [messaging.md](messaging.md); path selection and connections are in
[connectivity.md](connectivity.md).

Code: `xfer.rs` (sending, serving, downloading, slow-link rules), `storage.rs` (files kept inside the data
directory: export, cleanup, usage), `disk.rs` (free space), `sanitize.rs` (names from other devices),
`config.rs` (`Tuning`), and in the platform layer (see [overview.md](overview.md#the-platform-layer))
`sys/native/fs.rs` (file access), `sys/native/disk.rs` (asking the system for free space) and
`sys/native/quarantine.rs` (operating-system marks on received files).

## Overview

- Sending a file writes a **file entry**: a signed message with the file's name, size, type and BLAKE3 hash,
  sent to the chosen recipients like any message. The bytes do not travel with it.
- The **receiver pulls** the bytes when it wants them, from the author or from another recipient that already
  has the whole file. Every source is checked against the hash the author signed.
- Bytes always travel over a **direct connection, the relay, or Bluetooth**, end-to-end encrypted. They never
  go through the server mailbox, and the server never stores files.
- On **slow links** (relay and Bluetooth) large files wait for the user's agreement; a direct connection is
  never limited.
- Received files are kept **inside the app's data directory**, not in a downloads folder. The user previews
  them in the app and exports ("saves") copies.

## Sending

### What a send produces

`send_files(paths, to)` and `send_files_moving(paths, to)` produce one file entry per file:

| Field | Meaning |
|---|---|
| `name` | File name as on the sender (not sanitized; display only). |
| `size` | Size in bytes. |
| `mime` | Type guessed from the extension by the sender (never trusted for display decisions). |
| `batch_id` | 16 random bytes shared by the files of one send, present when more than one path or a folder was sent. |
| `rel_path` | For files inside a sent folder: `<folder>/<sub folders>/<name>`, `/` separated. |
| `blake3` | Hash of the whole content, part of the signed message. |

Folders are walked recursively; symbolic links are skipped. At most 10,000 files go in one send
(`MAX_FILES_PER_SEND`). An empty folder is an error.

Every file is read once to compute its hash before its entry is written; the node reports progress with
`SendPreparing` events. If a file changes while it is read (size or modification time differ afterwards), the
send fails. After hashing, the entries and their deliveries are written in one transaction and delivered as
described in [messaging.md](messaging.md).

### By reference or handed over

| Method | Used on | The file |
|---|---|---|
| `send_files` | Desktop (files the user picked, dropped or pasted) | Is referenced at its current absolute path, not copied. Paths inside the data directory are refused, except files FerryBeam keeps under `files/` (forwarding a received file). A folder that contains the data directory is refused. |
| `send_files_moving` | Phones, browser; on desktop, pictures pasted from the clipboard | Is **moved** into `<data_dir>/files/sent/<16 random hex digits>/` (a rename on the same volume, otherwise copy then delete), then sent from there. The app passes temporary copies it made of what the user picked; the originals disappear. Paths inside the data directory, or containing it, are refused. |

The sender records the source's size and modification time. If the file is later changed or removed, the
entry becomes `SourceUnavailable` the next time someone asks for it, and an `Error` event with code
`source_unavailable` is emitted.

## Downloading

### Automatic download

When a file entry arrives, the download starts by itself if the file's size is within the
`auto_download_limit` setting (default: unlimited on desktop, 20 MiB on phones and in a browser; `None` means no
limit).
Otherwise the entry stays `Remote` until the user calls `download(item)`. Starting a download also asks the
server to wake the author if it is offline (see [messaging.md](messaging.md#wake-up)).

### Where the bytes come from

The receiver tries, in order: the **author**, then the **other recipients** of the same message that are
current members and connected. Nobody else is asked. A holder serves the file only if all of these hold, and
otherwise answers `NotFound`, the same answer for every reason, so a device that is not a recipient cannot tell
whether the message exists:

1. the requesting device is a current member;
2. the holder still has the message (it was not deleted there);
3. the requesting device is one of the message's recipients;
4. the holder is the author and its source file is unchanged, or the holder has a complete, verified copy that
   is unchanged since it was verified.

If the author reports that its source changed and no other holder has the file, the entry becomes
`SourceUnavailable`. If neither the author nor any other recipient is a member any more, the file can never be
fetched: the entry becomes `SourceUnavailable` with error code `not_member`, the download stops and the partial
file is kept. This is checked whenever the roster changes.

### File states (`FileState`)

| State | Meaning | Next |
|---|---|---|
| `Local` | This device sent the file and its source is valid. | `SourceUnavailable` |
| `Remote` | Not downloaded and not queued (above the automatic limit, cancelled, or the local copy was deleted). | `Queued` on `download()` |
| `Queued` | Waiting for a download slot (four at a time) or the first connection attempt. | `Downloading` or a waiting state |
| `Downloading` | Bytes are arriving. | `Done`, a waiting state, `Failed` |
| `WaitingDirect` | On a slow link, and a rule or the user's answer says to wait for a direct path. | `Downloading` when a direct path appears |
| `NeedRelayConfirm` | Waiting for the user to answer "send over the slow link?" (`RelayConfirmNeeded` event). | `Downloading` or `WaitingDirect` after `confirm_relay` |
| `WaitingPeer` | Neither the author nor another recipient is reachable; retries automatically when a peer connects (and every 1 to 30 seconds). | `Downloading` |
| `Done` | Received completely, hash verified, renamed to its final name. | `Remote` when the local copy is deleted or found changed |
| `Failed` | Failed; `error_code` says why (`too_large`, `insufficient_space`, `hash_mismatch`, ...). `download()` retries. | `Queued` |
| `SourceUnavailable` | The source changed on the sender, no member is left who could serve it (`not_member`), or, for this device's own entry, the kept copy was deleted. | `Queued` on `download()` (another recipient may have it) |

`TransferProgress` events report the state, bytes done and the path the bytes are actually on (`Direct`,
`Relay` or `Bluetooth`; `Offline` while no connection is in use). A completed item records which path the last
bytes took (`done_path`).

### Uploads (`UploadState`)

The device serving a file reports `UploadProgress` events (and `uploads()` lists running uploads):

| State | Meaning |
|---|---|
| `Sending` | Another device is downloading the file from this one. |
| `Done` | The other device received everything it asked for. If this device is the author, that recipient's delivery becomes `done`. |
| `Aborted` | The stream ended early (connection lost, cancelled by the receiver, source changed). The receiver may come back for the rest. |

A holder serves up to 16 files at once per incoming transfer connection.

## The transfer protocol

File bytes use their own connection (ALPN `ferrybeam/xfer/3`), opened on demand and closed after 30 idle
seconds; only members are accepted. Each file is one bidirectional QUIC stream:

```mermaid
sequenceDiagram
    participant R as Receiver
    participant S as Holder
    R->>S: XferRequest { item, offset, policy, relay_ok, bt_ok }
    S->>R: XferHeader { status, size }
    S->>R: data frames (each tagged with the sender's path)
    S->>R: XferTrailer { BLAKE3 of the whole file }
```

The holder sends from `offset` to the end in chunks of 256 KiB and checks the slow-link rules before every
chunk, so a change of path mid-transfer takes effect at once. Frame layouts are in [protocol.md](protocol.md).

### Resume

- The receiver writes into `<final name>.fbpart` next to where the file will end up.
- After an interruption (connection lost, app stopped, device restarted) it asks again with
  `offset = actual length of the .fbpart`, not a value from the database. Unfinished downloads restart when the
  node starts.
- When the trailer arrives, the whole file (including the part received earlier) must hash to the value in the
  signed entry. Only then is it renamed to its final name, claimed so that an existing file is never replaced.
- If the hash does not match, the partial file is cleared and the download tried once more; a second mismatch
  ends in `Failed` with `hash_mismatch`.
- `cancel(item)` stops the download and deletes the partial file (back to `Remote`).
- When the node starts, partial files that have not changed for seven days (`Tuning::stale_part_after`) are
  deleted; a download still wanted starts over.

## Slow links

The relay and Bluetooth are **slow links**. A direct connection is never limited. Messages and roster updates
use any link; the rules below apply to file bytes only.

For a large file on a slow link, two nearby devices may make a temporary [Wi-Fi link](wifi-link.md). While it is up,
their transfers move to it, count as direct, and a pending question about the slow link goes away; when it ends they
continue here, from where they stopped.

### The setting

`slow_files` (`SlowFiles`) is a setting of the **receiving** device, on the app's settings page as "When the connection is
slow" (ask above a size, don't ask, always wait):

| Value | File on a slow link |
|---|---|
| `AskAbove(n)` (default, 10 MiB: `Tuning::default_slow_file_limit`) | Files up to `n` bytes go without asking. Larger files wait, and the user is asked (`RelayConfirmNeeded`). |
| `Unlimited` | Every file goes without asking. |
| `Never` | File bytes travel only over a direct path. This also stops this device from **sending** file bytes over a slow link. |

The answer to `confirm_relay(item, allow)` is stored per file: `true` lets that file use any slow link from then
on; `false` makes it wait for a direct path (`WaitingDirect`).

### Hard limits the user cannot override

- **`Offline` relay policy:** no relay is used, so no file bytes go over a relay. Bluetooth follows the setting
  above.
- **Shared relay cap:** on a shared relay (FerryBeam's own or iroh's public relays) files larger than
  `Tuning::shared_relay_file_cap` (100 MiB by default; the app may set it) never travel over the relay. A relay
  the user runs has no cap. This keeps the free official relay a fallback for small transfers rather than a
  file-hosting route.
- **Bluetooth** has no size cap in the core.

In these cases the item is `WaitingDirect` and the user is not asked.

### Who decides

The two ends of a connection can see different paths (one already direct, the other still on the relay), and
the bytes take the **sender's** path. So:

- The receiver states its policy in the request, plus `relay_ok` / `bt_ok`: this file may use the relay /
  Bluetooth (it is within the receiver's limit, or its user agreed).
- The sender checks its own path before every chunk. It holds the file back if either side refuses that link
  (either side `Never`, `Offline` on the relay, the shared relay cap on either side) or if the receiver has not
  agreed to that link. It first waits up to two seconds to see whether its path leaves the slow link, since a
  new connection usually starts on the relay and moves to a direct path moments later.
- When held back, the receiver keeps the partial file and asks again every 1.5 seconds, or at once when its path
  or settings change. It also applies its own check to the path it sees.
- The waiting state shows only after one second. The user is asked only after the slow link has lasted
  `Tuning::relay_grace` (15 seconds) without interruption, and about the link the sender reported being on.

A receiver could claim agreement it did not get; the data stays end-to-end encrypted, and the sender's own
`Never` or cap still applies.

## Storage of received files

### Layout

```text
<data_dir>/
  files/                                   written only by the core
    received/<first 16 hex digits of author>-<stamp>/<sanitized name>      received files (and .fbpart while downloading)
    sent/<16 random hex digits>/<name or folder>                           files handed over for sending (phones, browser, pictures pasted on desktop)
```

- Each received item has its own folder, so the stored name is simply the sanitized original name. A folder's
  `rel_path` structure is **not** rebuilt inside the app; it is used only when exporting.
- The folder name uses 64 bits of the author's ID: forging a key that shares them is not feasible, and a
  collision would only put two files in one folder (names never overwrite).
- On Unix the data directory is created readable by the owner only (`0700`). Where the data directory lives on
  each platform, and whether it is backed up, is in [platform-notes.md](../development/platform-notes.md).

### Relative paths

The database records files under `files/` relative to the data directory, with `/` separators (for example
`files/received/0a1b2c3d4e5f6071-1830000000000000000/photo.jpg`); files outside it (desktop sends) keep their
absolute path. A relative path is resolved against the data directory passed at start-up; a segment that is
empty, `.`, `..`, or contains `\`, `:` or NUL makes the file count as missing, so nothing outside the data
directory is ever derived from stored text. The data directory can therefore move as a whole (an iOS app update
moves the app container) and completed files, partial downloads and handed-over files are all still found.

The API always returns resolved absolute paths (`FileItem.local_path`); `FileItem.internal` says whether the
file is kept by FerryBeam (can be exported and cleaned up) or is a desktop source referenced in place.

### Preview and export

- **Preview** uses `FileItem.local_path` (set for `Done` and `Local`).
- **Export** (`export(items, dest_dir)`, desktop "Save") copies each file to
  `dest_dir/<rel_path folders>/<sanitized name>`. Existing files are never replaced (`name (1).ext` is used
  instead); existing folders are merged into. The source's size and modification time are checked before and
  after copying; free space on the destination is checked first. The internal copy stays, because other
  recipients may still fetch it from this device. The export time is recorded (`exported_at_ms`).
- **App-side saving** (Android MediaStore or the system file picker, iOS share sheet or Photos) is done by the
  app, which then calls `mark_exported(items)` so the core records it. See [app.md](../development/app.md).

### Deleting and cleanup

| Operation | Effect |
|---|---|
| `delete(item)` / a retraction | The message goes, and the internal copy of its file with it. Exported copies and desktop sources stay. |
| `delete_stored(items)` | "Delete from FerryBeam": deletes the internal copies; the timeline entries stay. Received items go back to `Remote` (can be downloaded again, not automatically); this device's own items become `SourceUnavailable`. Items being transferred are skipped (`busy`). |
| `cleanup(rule, dry_run)` | Deletes internal copies by rule: older than a duration (by `stored_at_ms`), and/or exported at least once. With `dry_run` it only counts, for "this will free X". |

Cleanup never touches files outside `files/`, skips items being uploaded or downloaded, and keeps a file this
device sent while a recipient may still fetch it (some delivery is not finished and the message is younger than
`Tuning::delivery_ttl`, 30 days); those are counted as `kept_for_peers`. When several items refer to one
internal file (a forwarded file), the file is deleted only with the last of them. Nothing is deleted
automatically by age; the app offers the rules as buttons.

**Orphans.** At start and after each cleanup, files under `files/` that no item refers to and that have not
changed for an hour (`Tuning::orphan_grace`) are deleted, then empty folders. This covers deletions that failed
because a file was open (Windows), and crashes between moving a file in and writing its entry. A folder that
files are being moved into is skipped until its entries are written.

Leaving or being removed from a circle deletes no files. Deleting the whole data directory ("start over as a new
device" in the app) deletes all received files; the app warns about this.

### Storage usage and warnings

`storage_usage()` reports the received files kept, the files handed over for sending, how many of them were
exported, partial downloads, the total size of the data directory, and the free and total space of its volume.
It sets `over_limit` when FerryBeam uses more than 5 GiB (`Tuning::storage_warn_used`) and `low_space` when
less than 10 % of the volume is free (`Tuning::storage_warn_free_percent`). The conditions are checked after each completed
download, `delete_stored` and `cleanup`; a `StorageWarning` event is emitted when either becomes true (again only
after it was false in between). At start no event is sent; the app reads `storage_usage()`.

## Disk space

All checks concern the volume that holds the data directory.

- A file larger than `Tuning::max_file_size` (64 GiB) is not downloaded: `Failed` with `too_large`.
- Before a download starts or resumes, the bytes still needed (size minus the partial file) plus a reserve must
  fit in the free space. The reserve is `min(Tuning::min_free_space, volume capacity / 10)`, so 1 GiB by default
  and less on small volumes such as SD cards. If not: `Failed` with `insufficient_space`, partial file kept. The
  check is repeated just before data starts flowing.
- While writing, the free space is checked once a second. If it drops below half the reserve (other programs are
  writing too), or the system reports a full disk, the download stops with `insufficient_space` and the partial
  file is deleted to give the space back.
- Free space comes from `GetDiskFreeSpaceExW` on Windows and `statvfs` (space available to the user) on Unix.
  When the system cannot tell, downloads are not blocked.

## Names and marks from other devices

### Sanitizing

Names and paths announced by another device are untrusted (`sanitize.rs`):

- **File names:** any directory part is dropped; control characters, `< > : " / \ | ? *`, Unicode
  direction controls and look-alike slashes are replaced by `_`; leading and trailing spaces and trailing dots
  are removed; `.`, `..` and empty names become `file`; names longer than 200 bytes are shortened keeping the
  extension; Windows device names (`CON`, `NUL`, `COM1`, `LPT1`, the superscript-digit variants, also with an
  extension) get a leading `_`.
- **Relative paths:** empty, `.` and `..` segments are dropped (never interpreted), each segment is sanitized
  like a file name, and at most 32 levels are rebuilt. Before writing, a final check confirms the target is
  inside the destination.

### Operating-system marks

Received files are marked the way browsers mark downloads (`sys/native/quarantine.rs`), so the system checks them when
they are first opened:

- **macOS:** the `com.apple.quarantine` extended attribute, value `0081;<hex Unix seconds>;FerryBeam;`
  (Gatekeeper asks before opening an app, installer or similar).
- **Windows:** a `Zone.Identifier` alternate data stream with `ZoneId=3` (the "Mark of the Web", checked by
  SmartScreen and Office Protected View). Folders are not marked on Windows.
- **Other systems:** nothing.

The partial file is marked just before it is renamed to its final name, so the final name never exists without
the mark. `export` marks the copies of received files and every folder it creates for them (macOS). If marking
fails (for example on a FAT volume) a warning is logged and the file lands anyway. Writing the mark changes a
file's modification time on Windows, so the core marks before it records the time; the app must not add marks
to files the core keeps.

The app has further rules for opening untrusted files (in-app preview only for common image types, decoding
limits, no in-app HTML rendering, single-file `FileProvider` grants on Android). See
[app.md](../development/app.md).

## In a browser

A web device handles files like a phone, inside the browser's storage for its site (the origin private file
system):

- **Sending.** The page hands the browser's `File` objects to its worker, which copies each into its storage outside
  the data directory and hands the copies over with `send_files_moving`. Files over 100 MiB are refused by the page
  before that: they could not travel through the shared relay, the browser's only path.
- **Receiving.** Every transfer is on the relay ([connectivity.md](connectivity.md#a-device-in-a-browser)), so the
  slow-link rules always apply: files up to the `slow_files` limit (10 MiB) come by themselves within the automatic
  download limit, larger ones wait until the user agrees, and files over 100 MiB cannot be downloaded at all.
- **Saving.** There is no folder to export into. The page gets a kept file as a `File` (`ferrybeam_core::web::export_file`),
  shows pictures from it, saves files as browser downloads under the sanitized name, and then calls `mark_exported`.
  Received files carry no operating-system mark; the browser treats a saved file like any download.
- **Space.** Free space is what the browser grants the site (`navigator.storage.estimate()`). The browser may evict
  the site's storage under pressure unless it granted persistent storage, which the page requests once the device
  has other devices; clearing the site's data removes the device's files together with its identity.

## Limits

| Limit | Value | Where |
|---|---|---|
| Files per send | 10,000 | `MAX_FILES_PER_SEND` |
| Largest file downloaded | 64 GiB | `Tuning::max_file_size` |
| Concurrent downloads | 4 | `Tuning::max_concurrent_downloads` |
| Concurrent uploads per incoming connection | 16 | `xfer.rs` |
| Ask threshold on slow links (default) | 10 MiB | `Tuning::default_slow_file_limit` |
| Largest file over a shared relay | 100 MiB | `Tuning::shared_relay_file_cap` |
| Wait on a slow link before asking | 15 s | `Tuning::relay_grace` |
| Free-space reserve | min(1 GiB, capacity / 10) | `Tuning::min_free_space` |
| Stale partial files removed after | 7 days | `Tuning::stale_part_after` |
| Orphan files removed after | 1 hour unchanged | `Tuning::orphan_grace` |
| Sent files protected from cleanup | 30 days | `Tuning::delivery_ttl` |
| Storage warning | over 5 GiB used, or under 10 % free | `Tuning::storage_warn_used`, `storage_warn_free_percent` |
| Stored name length | 200 bytes | `sanitize::MAX_COMPONENT_BYTES` |
| Folder depth rebuilt on export | 32 | `sanitize::MAX_DEPTH` |
| Announced name / relative path | 1024 / 4096 bytes | `msg.rs` |
