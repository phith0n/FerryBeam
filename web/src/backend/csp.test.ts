/// <reference types="vite/client" />
import { describe, expect, it } from 'vitest';
import { OFFICIAL_RELAY, OFFICIAL_SERVER, connectSources, contentSecurityPolicy } from '../../csp';
// The core's own constants, as text.
import coreConfig from '../../../crates/ferrybeam-core/src/config.rs?raw';

function coreConstant(name: string): string {
  const found = new RegExp(`pub const ${name}: &str = "([^"]+)";`).exec(coreConfig);
  if (!found) throw new Error(`${name} not found in the core's config.rs`);
  return found[1];
}

describe('the hosts the policy allows', () => {
  it("are the core's official relay and server in the production build", () => {
    expect(OFFICIAL_RELAY).toBe(coreConstant('OFFICIAL_RELAY'));
    expect(OFFICIAL_SERVER).toBe(coreConstant('OFFICIAL_SERVER'));
    expect(connectSources('production')).toEqual([
      'https://relay.ferrybeam.com',
      'wss://relay.ferrybeam.com',
      'https://api.ferrybeam.com',
    ]);
  });

  it('cannot be changed in the production build', () => {
    const overrides = { relay: 'https://relay.example', server: 'https://api.example' };
    expect(connectSources('production', overrides)).toEqual(connectSources('production'));
  });

  it('are what a test build was built to use', () => {
    expect(connectSources('e2e', { relay: 'https://relay.test:8443/', server: 'http://127.0.0.1:8790' })).toEqual([
      'https://relay.test:8443',
      'wss://relay.test:8443',
      'http://127.0.0.1:8790',
    ]);
    expect(connectSources('e2e', { relay: 'http://localhost:3340' })).toEqual([
      'http://localhost:3340',
      'ws://localhost:3340',
    ]);
    // iroh's public relays cannot be named (trailing dot): the schemes.
    expect(connectSources('core')).toEqual(['https:', 'wss:']);
  });
});

describe('the policy', () => {
  const policy = contentSecurityPolicy(connectSources('production'));

  it('lets WebAssembly compile but nothing be evaluated or inlined', () => {
    expect(policy).toContain("script-src 'self' 'wasm-unsafe-eval'");
    expect(policy).not.toContain("'unsafe-eval'");
    expect(policy).not.toContain("'unsafe-inline'");
    expect(policy).toContain("default-src 'self'");
    expect(policy).toContain("worker-src 'self'");
  });

  it('allows connections to this origin and the official hosts only', () => {
    expect(policy).toContain(
      "connect-src 'self' https://relay.ferrybeam.com wss://relay.ferrybeam.com https://api.ferrybeam.com;",
    );
  });
});
