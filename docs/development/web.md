# The web version

The web version is a page that is a full FerryBeam device, for computers where nothing can be installed. It pairs,
sends and receives like the apps, with its own identity key and roster. This document describes how it is built;
day-to-day commands and the page's layout are in [web/README.md](../../web/README.md), browser behaviour in
[platform-notes.md](platform-notes.md#browser), hosting in [deployment.md](../operations/deployment.md#the-web-version).

What sets a web device apart from the others:

- It reaches other devices through its relay only, never directly, on a local network or over Bluetooth
  ([connectivity.md](../architecture/connectivity.md#a-device-in-a-browser)).
- It handles files like a phone: they are copied into the browser's storage, and the user saves them out
  ([file-transfer.md](../architecture/file-transfer.md#in-a-browser)).
- It is online only while its page is open; clearing the site's data loses its identity; one tab runs it at a time.
- Its platform is `web`. Apps and CLIs built before that platform existed show it as `cli`.

## Structure

```
page (main thread)                         dedicated worker
  src/ui/        Preact components           src/backend/worker.ts
  src/state/     AppStore                      loads core-pkg/ (WebAssembly)
  src/backend/   WorkerBackend  ── messages ──▶  crates/ferrybeam-web
                                ◀── replies ──     ferrybeam-core (sys/web)
                                ◀── events  ──       OPFS, IndexedDB, WebSocket
```

- **Page.** `web/` (Vite, TypeScript, Preact). The interface calls only the `Backend` interface
  (`src/backend/backend.ts`), whose types are the core's JSON. `AppStore` mirrors the backend's state and turns
  events into what the screens show. `src/backend/fake.ts` is an in-memory backend for interface work; only the
  development server loads it.
- **Worker.** `WorkerBackend` starts one dedicated module worker and posts each call to it. The worker loads the
  core's WebAssembly package and runs the node on its one thread. A node must not share a thread with a page, and
  the storage it needs (synchronous access handles of the origin private file system) exists only in workers.
- **Browser module.** `crates/ferrybeam-web` is the core built for `wasm32-unknown-unknown` with what a browser
  needs around it: the worker's start-up (the device's Web Lock, finishing a reset, mounting the file system and
  SQLite's store), the key protector, and the interface the worker calls. The core's platform layer for browsers
  (`sys/web`) is described in [overview.md](../architecture/overview.md#the-platform-layer); the host functions it
  exports in [core-api.md](../reference/core-api.md#26-in-a-browser).

## Between page and worker

The page posts a request with an id; the worker answers with one reply carrying that id (`src/backend/protocol.ts`).
Between replies the worker posts what happens by itself: the node's events, and log lines for the console.

| Request | Meaning |
|---|---|
| `boot` | Take the device's Web Lock, finish a reset that was begun, mount the storage. Fails with `data_dir_locked` when another tab holds the lock. |
| `start` | Open the identity key and start the node, with the device name and the build's relay and server. |
| `call` | Any other method of the node, by name, with JSON arguments; the core's JSON comes back unchanged. `forward_files` is the browser module's own: it sends kept files, named by their items, as new messages. |
| `send_files` | Browser `File`s and recipients: the worker copies the files into its storage, then sends them. |
| `open_file` | A kept file as a browser `File`, for showing a picture or saving a download. |
| `shutdown`, `reset` | Stop the node; give the device up (the worker is then ended, and the next one removes everything before it opens anything). |

A failed request carries the core's error code. A failure that is not the core's (the module did not load, the
worker died) arrives as `io`; at start the page shows it as a plain "couldn't start" with the details.

## Builds and the servers they talk to

Which relay and server the device uses is fixed when the page is built (`src/backend/config.ts`); nothing in the page
can change it at run time, and the page has no connection settings.

| Command (in `web/`) | Backend | Relay and server |
|---|---|---|
| `npm run dev` | fake | none: nothing leaves the page |
| `npm run dev:core` | real, development server | iroh's public relays and no server, or those named by `VITE_FB_RELAY` / `VITE_FB_SERVER` |
| `npm run build:e2e`, `npm run preview:e2e` | real, built like production | as `dev:core` |
| `npm run build:core && npm run build` | real, for users | FerryBeam's relay and server; the variables are ignored |

Only the last is ever deployed. Every other build allows whole schemes (`https:`, `wss:`) in its policy so that
iroh's public relays can be reached, and the hosting refuses such a build.

## Content-Security-Policy

`web/csp.ts` defines the policy: scripts, styles and workers from the page's own origin only, WebAssembly may be
compiled, and connections only to the page's origin and the relay and server of the build. The build writes it into
`index.html` as a `<meta>`; the host must also send it as an HTTP header on every response, because the worker is
governed by the headers of its own script. The official hosting takes the header from the built `index.html`
([deployment.md](../operations/deployment.md#the-web-version)); `npm run preview` serves the same way.
`src/backend/csp.test.ts` checks that the production policy names exactly the core's `OFFICIAL_RELAY` and
`OFFICIAL_SERVER`.

## The settings page

The page has three destinations, in the side rail on wide windows and the bottom bar on phones: Messages, Devices
and Settings (`src/ui/Settings.tsx`). Settings follows the apps' settings page for what exists in a browser, in
this order; every row has one default, and a person who never opens the page gets the best behaviour.

| Group | Row | Kept by |
|---|---|---|
| (first, a card) | FerryBeam Plus: what it gives, or until when a plan covers this device; the field for an activation code | the core (`plan`, `redeem_code`) |
| This device | Device name: opens the rename dialog (also reachable from the device's page on Devices) | the core (`rename`) |
| Files | Download automatically: a switch | the core (`auto_download_limit`) |
| Storage | Space used, file count, space left in the browser; clear files older than 30 days; clear files already saved | the core (`storage_usage`, `cleanup`) |
| Messages | Press Enter to send: shown only where a hardware keyboard is the norm (`(any-pointer: fine)`) | this browser |
| Appearance | Theme (follow system, light, dark); language (follow browser, 简体中文, 繁體中文, English, 日本語) | this browser |
| About | The build's version | the build |
| (last, set apart) | Reset this device | the core (`leave_circle`, then `reset`) |

- **Download automatically.** Every transfer of a browser is on the shared relay, where files above the slow-link
  limit (`slow_files`, 10 MiB) wait for the user and files above 100 MiB, or the plan's limit, cannot come at all
  ([file-transfer.md](../architecture/file-transfer.md#in-a-browser)). A larger automatic limit therefore changes
  nothing, and the row is a switch: on sets the core's browser default (20 MiB), off sets `0`. The row says up to
  which size files come by themselves: the smallest of the limit, `slow_files` and that cap.
- **Storage.** Each clean-up first runs `cleanup(rule, dry_run = true)`: with nothing to clear the page says so;
  otherwise it asks, naming the space it frees, and only then deletes. The numbers are read again each time the page
  opens and after a clean-up. The space left is what the browser grants the site.
- **Press Enter to send.** On (the default): Enter sends on a wide window and Shift+Enter starts a new line; on a
  narrow window Enter starts a new line. Off: Enter starts a new line and Ctrl+Enter (⌘+Enter on Apple devices)
  sends. An Enter that ends an input method's composition (`isComposing`, or `keyCode` 229) is never taken as
  sending. Where the row is not shown the default applies. The rules are in `src/ui/send-key.ts`.
- **Rename.** When the trimmed name equals another current device's name (ignoring case and direction controls),
  a quiet line under the field says so; saving is still allowed.
- **Version.** `vite.config.ts` defines `__FB_VERSION__`: `FERRYBEAM_VERSION` when the build's environment sets it,
  else `version` in `web/package.json`.

### Preferences of this browser

Theme, language and the send key belong to the browser, not to the device, and are kept in `localStorage`
(`src/state/prefs.ts`). A key exists only while a choice differs from its default:

| Key | Values | Default (no key) |
|---|---|---|
| `fb.theme` | `light`, `dark` | follow the system (`prefers-color-scheme`) |
| `fb.language` | `zh` (Simplified Chinese), `zh-Hant` (Traditional Chinese), `en`, `ja` | follow the browser (`navigator.languages`) |
| `fb.enterSends` | `off` | Enter sends |

Following the browser takes the first of its languages that is Chinese, English or Japanese, else English. Chinese is
Traditional when the tag has `Hant`, or names Taiwan, Hong Kong or Macau without `Hans` (`zh-TW`, `zh-HK`, `zh-MO`);
any other Chinese is Simplified.

Unknown values are read as the default. Every read and write is guarded: in a private window or with site data
blocked the page starts with the defaults and a change holds until the page is closed. A change applies at once:
the theme as `data-theme` on `<html>` (the stylesheet's dark colours apply under `prefers-color-scheme: dark`
unless it is `light`, and always when it is `dark`), the language by switching the strings and re-rendering. They
are applied before the first render. The default device name given to the core always uses the browser's language,
never the one picked here.

## Keys and storage

The identity key is sealed and kept in the origin private file system; the key that seals it is stored in IndexedDB
under a non-extractable `CryptoKey`. What that protects against, and what it does not, is in
[security.md](../architecture/security.md#device-keys-and-their-storage). Everything else the device keeps (database,
received and sent files) is in the same site storage, so clearing the site's data is a full reset.
