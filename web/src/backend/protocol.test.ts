/// <reference types="vite/client" />
import { describe, expect, it } from 'vitest';
import { BackendError } from './backend';
import { backendError, wireError } from './protocol';
// The core's error codes, as text.
import coreErrors from '../../../crates/ferrybeam-core/src/error.rs?raw';

describe('failures sent by the worker', () => {
  it("keep the core's error code and message", () => {
    // What the core rejects with: an Error that has `code`.
    const thrown = Object.assign(new Error('the pairing ticket has expired'), { code: 'ticket_expired' });
    const sent = wireError(thrown);
    expect(sent).toEqual({ code: 'ticket_expired', message: 'the pairing ticket has expired' });
    const error = backendError(sent);
    expect(error).toBeInstanceOf(BackendError);
    expect(error.code).toBe('ticket_expired');
    expect(error.message).toBe('the pairing ticket has expired');
  });

  it('report another tab running the device as data_dir_locked', () => {
    const sent = wireError(Object.assign(new Error('FerryBeam is open in another tab'), { code: 'data_dir_locked' }));
    expect(backendError(sent).code).toBe('data_dir_locked');
  });

  it('are `io` when the failure is not the core\'s (module not loaded, a bug)', () => {
    expect(wireError(new TypeError('Failed to fetch'))).toEqual({ code: 'io', message: 'Failed to fetch' });
    expect(wireError('boom')).toEqual({ code: 'io', message: 'boom' });
    expect(wireError(undefined)).toEqual({ code: 'io', message: 'undefined' });
    expect(wireError({ code: 42 }).code).toBe('io');
    // Plain objects thrown by the worker's own checks.
    expect(wireError({ code: 'unsupported', message: 'no synchronous file access' })).toEqual({
      code: 'unsupported',
      message: 'no synchronous file access',
    });
  });

  it('map a code this page does not know to `io`, keeping it in the message', () => {
    const error = backendError({ code: 'brand_new_code', message: 'something new' });
    expect(error.code).toBe('io');
    expect(error.message).toBe('brand_new_code: something new');
  });

  it("knows every error code the core has", () => {
    const names = /pub fn as_str\(&self\)[^]*?\n {4}\}/.exec(coreErrors)?.[0] ?? '';
    const codes = [...names.matchAll(/=> "([a-z_]+)"/g)].map((m) => m[1]);
    expect(codes.length).toBeGreaterThan(20);
    for (const code of codes) expect(backendError({ code, message: 'x' }).code).toBe(code);
  });
});
