# FerryBeam web

The web version of FerryBeam: a page that is a full FerryBeam device, for computers where nothing can be installed.
The core library runs as WebAssembly in a Web Worker behind the `Backend` interface; this directory holds the user
interface, a fake backend for development, and the seam where the real backend plugs in.

Stack: Vite, TypeScript, Preact. Runtime dependencies are `preact` and `uqr` (QR codes), pinned exactly. The page
uses system fonts, makes no requests to other origins, and runs under the Content-Security-Policy that the build
adds to `index.html` (no inline script or style; images only from `blob:`).

## Commands

Run in `web/` (Node 20 or newer).

```
npm install          # once
npm run dev          # development server with the fake backend: http://localhost:5173
npm run typecheck    # tsc --noEmit
npm test             # vitest: store and formatting logic
npm run build        # typecheck, then the production bundle in dist/
npm run preview      # serves dist/ on http://localhost:4173
```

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

The fake and the "Dev" panel are loaded only behind `import.meta.env.DEV`, so a production build contains neither
(and no `?fake=` handling).

## Layout

```
index.html              page shell; the build adds the CSP meta tag (vite.config.ts)
src/main.tsx            boot: browser check, one-tab lock, backend, store, render
src/app-entry.ts        createBackend(): the one place that picks the backend
src/env.ts              browser support check, tab lock (Web Locks), default device name
src/backend/backend.ts  Backend interface and model types (the core's serde JSON)
src/backend/model.ts    helpers over the model types (scopes, item order)
src/backend/events.ts   async event subscriptions
src/backend/fake.ts     in-memory fake backend (development and tests only)
src/state/store.ts      AppStore: mirrors backend state, turns events into notices
src/i18n.ts             Chinese and English strings, picked from the browser language
src/format.ts           sizes, times, file kinds, picture types, safe download names
src/ui/                 Preact components
src/dev/                development-only backend factory and panel
```

## Plugging in the real backend

Write `src/backend/worker.ts` exporting a class that implements `Backend` (from `src/backend/backend.ts`) and
replace the `throw` in `createBackend()` in `src/app-entry.ts` with it. Nothing else changes. The model types are
the JSON the core's types serialize to; the backend passes it through. Its contract:

- `start` fails with `data_dir_locked` when another tab runs the device; the page then shows that state.
- `sendFiles(files, to)` copies the browser `File`s into the device's own storage, then sends (as
  `send_files_moving` does on phones), with `send_preparing` events while it copies and hashes.
- `openFile(item)` returns the bytes of a `done` file (or a `local` one sent from here) as a `File` named with the
  core's sanitized name; the page previews pictures from it and saves files as browser downloads, then calls
  `markExported`.
- `reset()` shuts the node down and deletes everything the browser keeps for the device; the next `start` creates a
  new device. "Sign out of this device" is `leaveCircle()` followed by `reset()`.
- `events()` is an async iterable; `close()` ends it.

The page itself makes no network requests. If the worker's script is served from this origin, its own
Content-Security-Policy comes from that response's headers (it needs `'wasm-unsafe-eval'` and `connect-src` for the
relay and server).

## Rules the interface follows

- Everything that comes from another device (names, file names, text) is rendered as text only. Pictures are shown
  only for `jpg`, `jpeg`, `png`, `gif`, `webp` and `bmp` files up to 50 MB, decoded as the type their name says;
  SVG, HTML and every other file are only saved, never displayed. Saved files go out as
  `application/octet-stream` under a cleaned name.
- Files over 100 MB cannot travel through the shared relay, which is the browser's only path: the page refuses to
  send them and says so on received ones.
- Words like "relay", "direct" or "ticket" do not appear; the web version always connects through the server, so a
  connected device reads "Connected" with the dashed route glyph.
