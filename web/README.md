# FerryBeam web

The web version of FerryBeam: a page that is a full FerryBeam device, for computers where nothing can be installed.
The core library runs as WebAssembly in a dedicated Web Worker behind the `Backend` interface; this directory holds
the user interface, the page's side of that backend, and a fake backend for interface development.

Stack: Vite, TypeScript, Preact. Runtime dependencies are `preact` and `uqr` (QR codes), pinned exactly. The page
uses system fonts and makes no requests to other origins itself; its worker connects to the relay and the server
and to nothing else. Both run under the Content-Security-Policy described below.

## Commands

Run in `web/` (Node 20 or newer).

```
npm install             # once
npm run dev             # development server with the fake backend: http://localhost:5173
npm run typecheck       # tsc --noEmit
npm test                # vitest: store, preferences, send key, formatting, the worker protocol, the policy

npm run build:core      # the core as WebAssembly into core-pkg/ (crates/ferrybeam-web/build.sh)
npm run build           # typecheck, then the production bundle in dist/
npm run preview         # serves dist/ on http://localhost:4173 with the policy as a header
```

`npm run dev`, `typecheck` and `test` need nothing but Node. Everything that runs the real backend needs the core's
WebAssembly package first: `npm run build:core` (what it needs is in
[getting-started.md](../docs/development/getting-started.md#the-browser-module)). The package is not checked in;
build it again after the core changes.

The production build is `npm run build:core && npm run build`.

## Builds and the servers they talk to

Which servers the device's node talks to is fixed when the page is built (`src/backend/config.ts`); nothing in the
page can change it at run time.

| Command | Backend | Relay and server |
|---|---|---|
| `npm run dev` | fake | none: nothing leaves the page |
| `npm run dev:core` | real, development server | never FerryBeam's own: iroh's public relays, no server |
| `npm run build:e2e`, `npm run preview:e2e` | real, built like production | never FerryBeam's own: iroh's public relays, no server |
| `npm run build`, `npm run preview` | real | FerryBeam's relay and server |

For the two middle rows (and only for them) `VITE_FB_RELAY` and `VITE_FB_SERVER` name a relay and a server to use
instead, for example a local stack: `VITE_FB_RELAY=http://localhost:3340 VITE_FB_SERVER=http://localhost:8080 npm
run dev:core`. The production build does not read them. `VITE_FB_TRACE=1` makes the worker log every address it
contacts. `npm run build:core:dev` builds the core with its log in the worker's console and the file system
self-test (`await ferrybeam.selfTest()` in the console of `npm run dev:core`); a production build must use
`npm run build:core`.

## Development backend

`npm run dev` runs against `src/backend/fake.ts`: three devices, some history, transfers at the free relay's
speed, pairing that succeeds after a moment. The "Dev" button (bottom left) makes things happen: incoming texts,
files and pictures, a 40 MB file that asks before downloading, a 300 MB file that is too large for the web version,
a join request, the phone scanning the QR code, this device being removed, a background error, devices going
online and offline, FerryBeam's server going out of reach and coming back (the page says so after 10 s without a
break and clears the notice by itself). Once the device has other devices, the page asks the browser once per load to
keep its data (`navigator.storage.persist()`); development builds log the answer to the console. Pasted pairing codes succeed unless they contain `expired` or `unreachable`.

`?fake=` picks how the fake starts:

| Value | State |
|---|---|
| (none) | Paired with three devices |
| `fresh` | A new device: the first-run pairing page |
| `start_failed` | The device's data cannot be opened |
| `locked` | The core reports another tab holding the device |
| `unsupported` | The browser check fails |

Opening the page in a second tab shows "already open in another tab"; closing the first tab lets the second continue.

The fake and the "Dev" panel are loaded only by `npm run dev`, so no other build contains them (or any `?fake=`
handling).

## Layout

```
index.html              page shell; the build adds the CSP meta tag (vite.config.ts)
csp.ts                  the Content-Security-Policy and the hosts it allows
core-pkg/               the core's WebAssembly package (built, not checked in)
src/main.tsx            boot: browser check, "another tab?", backend, store, render
src/app-entry.ts        createBackend(): the one place that picks the backend
src/env.ts              browser support check, the device lock (Web Locks), default device name
src/backend/backend.ts  Backend interface and model types (the core's serde JSON)
src/backend/model.ts    helpers over the model types (scopes, item order)
src/backend/events.ts   async event subscriptions
src/backend/config.ts   the device's profile and lock; which servers a build talks to
src/backend/worker-backend.ts  the real backend's side in the page: one message per call
src/backend/worker.ts   the dedicated worker: loads the core, runs the node, answers the page
src/backend/protocol.ts the messages between the two, and how failures cross
src/backend/fake.ts     in-memory fake backend (development and tests only)
src/state/store.ts      AppStore: mirrors backend state, turns events into notices
src/state/prefs.ts      this browser's preferences (theme, language, send key) in localStorage
src/i18n.ts             Simplified and Traditional Chinese, English and Japanese strings: the browser's language unless one is picked in Settings
src/format.ts           sizes, times, file kinds, picture types, safe download names
src/ui/                 Preact components (Messages, Devices, Settings)
src/dev/                development-only backend factory and panel
```

## The real backend

`WorkerBackend` (`src/backend/worker-backend.ts`) implements `Backend` by posting each call to a dedicated module
worker (`src/backend/worker.ts`) and waiting for its reply. The worker loads the core (`crates/ferrybeam-web`,
WebAssembly), and the core's JSON passes through unchanged in both directions.

- **One tab runs the device.** Whoever runs the device holds the Web Lock `ferrybeam/default`: the worker, for as
  long as it lives (the page itself when the backend is the fake). `start` fails with `data_dir_locked` when another
  tab's worker holds it; the page then says so, waits for the lock to come free and starts again.
- **Storage.** Everything the device keeps is in this origin's private file system (`ferrybeam/default/`: files and
  the database) and in the IndexedDB database `ferrybeam/default` (the key that protects the device's identity
  key). The identity key is sealed with a key the browser keeps under a non-extractable `CryptoKey`; without it the
  device does not start (`key_protector`), and it is never replaced silently.
- **`sendFiles(files, to)`** copies the browser `File`s into the device's own storage, then sends (as
  `send_files_moving` does on phones), with `send_preparing` events while it hashes.
- **`openFile(item)`** returns the bytes of a `done` file (or a `local` one sent from here) as a `File` named with
  the core's sanitized name; the page previews pictures from it and saves files as browser downloads, then calls
  `markExported`.
- **`reset()`** stops the node and marks the device's data for removal, ends the worker, and has a new worker
  remove everything (files, database, key) before anything is opened. A reset that is interrupted is finished by
  the next start. The next `start` creates a new device. "Sign out of this device" is `leaveCircle()` followed by
  `reset()`.
- **Failures** reach the page as `BackendError` with the core's error code; a failure that is not the core's (the
  module did not load) is `io`.
- `events()` is an async iterable; `close()` ends it.

## Content-Security-Policy and hosting

`csp.ts` holds the policy; the production one is:

```
default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' blob:;
connect-src 'self' https://relay.ferrybeam.com wss://relay.ferrybeam.com https://api.ferrybeam.com;
worker-src 'self'; font-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'
```

- The node connects to its relay (`wss://relay.ferrybeam.com/relay`, and `https://relay.ferrybeam.com/ping` to
  measure it) and to the server's API (`https://api.ferrybeam.com/v1/...`), and to nothing else.
  `'wasm-unsafe-eval'` lets the core's WebAssembly be compiled; nothing is evaluated or inlined.
- **The host must send the policy as an HTTP header on every response.** A dedicated worker takes its policy from
  the response its own script came with, not from the page: served without the header, the worker runs under no
  policy at all, and the `<meta>` the build puts in `index.html` covers the page only. `npm run preview` serves
  `dist/` this way.
- The browser caches the worker's script together with that header. The script's name changes only when its
  content does, so after changing the policy alone a cached copy would keep the old one: serve
  `assets/worker-*.js` so that it is revalidated (`Cache-Control: no-cache`), or change the policy only with a
  release. The other files under `assets/` have content-hashed names and can be cached for ever; `index.html` must
  be revalidated.
- `.wasm` must be served as `application/wasm` (the module is compiled while it downloads).
- Builds that are not for users allow `https:` and `wss:` in `connect-src` unless a relay was named: iroh's public
  relays have addresses a policy cannot list.

## Rules the interface follows

- Everything that comes from another device (names, file names, text) is rendered as text only. Pictures are shown
  only for `jpg`, `jpeg`, `png`, `gif`, `webp`, `bmp` and `avif` files up to 50 MB, decoded as the type their name
  says, and for `heic` and `heif` in a browser that decoded a sample when the page started (Safari);
  a file named `.pdf` can be opened in the browser's own PDF reader, in a tab of its own and always as
  `application/pdf`, where the browser has one (`navigator.pdfViewerEnabled`). SVG, HTML and every other file are
  only saved, never displayed. Saved files go out as `application/octet-stream` under a cleaned name.
- Files over 100 MB (more when a FerryBeam Plus plan allows it) cannot travel through the shared relay, which is the
  browser's only path: the page refuses to send them and says so on received ones.
- Words like "relay", "direct" or "ticket" do not appear; the web version always connects through the server, so a
  connected device reads "Connected" with the dashed route glyph.
