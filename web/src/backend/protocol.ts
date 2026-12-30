// What the page and its worker say to each other.
//
// The page posts a `Request` with an id; the worker answers with one
// `Reply` carrying that id. Between replies the worker posts what happens
// by itself (`Push`): the node's events, lines for the console.

import { BackendError, type ErrorCode, type ItemId, type NodeEvent, type SendTo } from './backend';

/** What the core's `start` takes (`StartOptions` in `crates/ferrybeam-web/src/wire.rs`). */
export interface CoreStartOptions {
  device_name: string;
  /** True only in a production build: an unset relay or server is FerryBeam's own. */
  official_services: boolean;
  relay?: string | null;
  server_url?: string | null;
}

export type Request = { id: number } & (
  | { op: 'boot'; profile: string }
  | { op: 'start'; profile: string; options: CoreStartOptions }
  | { op: 'call'; method: string; args: unknown[] }
  | { op: 'send_files'; files: File[]; to: SendTo }
  | { op: 'open_file'; item: ItemId }
  | { op: 'shutdown' }
  | { op: 'reset'; profile: string }
  | { op: 'self_test'; profile: string }
);

/** A request without its id. */
export type RequestBody = Request extends infer R ? (R extends { id: number } ? Omit<R, 'id'> : never) : never;

export interface WireError {
  code: string;
  message: string;
}

export type Reply = { id: number; ok: true; value: unknown } | { id: number; ok: false; error: WireError };

export type Push = { event: NodeEvent } | { log: string; level: 'info' | 'warn' | 'error' };

export type FromWorker = Reply | Push;

const CODES: ReadonlySet<string> = new Set<ErrorCode>([
  'invalid_argument',
  'invalid_ticket',
  'ticket_expired',
  'ticket_refused',
  'pairing_rejected',
  'pairing_timeout',
  'pairing_unreachable',
  'pairing_interrupted',
  'pairing_busy',
  'not_member',
  'no_recipients',
  'not_found',
  'invalid_state',
  'data_dir_locked',
  'too_large',
  'source_unavailable',
  'hash_mismatch',
  'insufficient_space',
  'key_protector',
  'storage',
  'io',
  'network',
  'protocol',
  'crypto',
  'unsupported',
  'invalid_code',
  'shutdown',
  'removed_from_circle',
  'no_source',
  'mailbox_full',
  'mailbox_forbidden',
]);

/**
 * What a failure in the worker is sent as. The core rejects with an `Error`
 * that has its error code as `code`; anything else (the module did not
 * load, a bug) has none and is sent as `io`.
 */
export function wireError(thrown: unknown): WireError {
  if (typeof thrown === 'object' && thrown !== null) {
    const { code, message } = thrown as { code?: unknown; message?: unknown };
    return {
      code: typeof code === 'string' ? code : 'io',
      message: typeof message === 'string' && message !== '' ? message : String(thrown),
    };
  }
  return { code: 'io', message: String(thrown) };
}

/** The `BackendError` the page throws for a failure the worker sent. An unknown code is `io`. */
export function backendError(error: WireError): BackendError {
  const code = CODES.has(error.code) ? (error.code as ErrorCode) : 'io';
  const message = code === error.code ? error.message : `${error.code}: ${error.message}`;
  return new BackendError(code, message);
}
