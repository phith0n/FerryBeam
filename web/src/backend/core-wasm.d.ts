// The WebAssembly build of the core (crates/ferrybeam-web), as `build.sh`
// puts it in `web/core-pkg/` (not checked in). Declared here so that the
// page type-checks without it; `vite.config.ts` maps the names to the files.

declare module 'ferrybeam-core-wasm' {
  /** Loads and instantiates the module from `module_or_path`. */
  export default function init(options: { module_or_path: string | URL }): Promise<unknown>;
  /** Lock, pending reset, file system and database store for `profile`. */
  export function boot(profile: string): Promise<void>;
  /** Starts the node. `options`: JSON of `CoreStartOptions`. */
  export function start(options: string): Promise<void>;
  export function shutdown(): Promise<void>;
  /** Stops the node and marks the profile for removal by the next `boot`. */
  export function reset(): Promise<void>;
  /** One `Node` call: JSON array in, JSON out. */
  export function call(method: string, args: string): Promise<string>;
  export function send_files(files: File[], to: string): Promise<string>;
  export function open_file(item: string): Promise<File>;
  /** The next event as JSON; `undefined` when the node stops. */
  export function next_event(): Promise<string | undefined>;
  /** Only in a build with `--dev-tools`. */
  export const log_to_console: (() => void) | undefined;
  /** Only in a build with `--dev-tools`. */
  export const fs_self_test: (() => Promise<string>) | undefined;
}

declare module 'ferrybeam-core-wasm-bg?url' {
  const url: string;
  export default url;
}

interface ImportMetaEnv {
  /** Not in production builds: the relay to use instead of iroh's public ones. */
  readonly VITE_FB_RELAY?: string;
  /** Not in production builds: the server to use. */
  readonly VITE_FB_SERVER?: string;
  /** Not in production builds: `1` logs every address the worker contacts. */
  readonly VITE_FB_TRACE?: string;
}
