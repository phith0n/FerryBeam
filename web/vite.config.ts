import { loadEnv, type Plugin } from 'vite';
import { defineConfig } from 'vitest/config';
import { connectSources, contentSecurityPolicy } from './csp.ts';
import pkg from './package.json' with { type: 'json' };

/** A file of the core's WebAssembly package, built by `npm run build:core` (not checked in). */
function corePkg(file: string): string {
  const path = decodeURIComponent(new URL(`./core-pkg/${file}`, import.meta.url).pathname);
  // `/C:/...` on Windows.
  return path.replace(/^\/([A-Za-z]:\/)/, '$1');
}

/**
 * Adds the policy to the built page (the dev server injects scripts and
 * styles of its own, so it runs without one).
 */
function cspMeta(policy: string): Plugin {
  return {
    name: 'ferrybeam-csp',
    apply: 'build',
    transformIndexHtml(html) {
      return html.replace(
        '<meta charset="utf-8" />',
        `<meta charset="utf-8" />\n    <meta http-equiv="Content-Security-Policy" content="${policy}" />`,
      );
    },
  };
}

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, '.', ['VITE_FB_', 'FERRYBEAM_VERSION']);
  // The version Settings shows: FERRYBEAM_VERSION when the build sets it,
  // else package.json's (docs/development/releasing.md).
  const version = env.FERRYBEAM_VERSION || pkg.version;
  const policy = contentSecurityPolicy(
    connectSources(mode, { relay: env.VITE_FB_RELAY, server: env.VITE_FB_SERVER }),
  );
  return {
    plugins: [cspMeta(policy)],
    define: { __FB_VERSION__: JSON.stringify(version) },
    resolve: {
      alias: [
        { find: /^ferrybeam-core-wasm-bg(\?.*)?$/, replacement: `${corePkg('ferrybeam_web_bg.wasm')}$1` },
        { find: /^ferrybeam-core-wasm$/, replacement: corePkg('ferrybeam_web.js') },
      ],
    },
    worker: { format: 'es' },
    build: {
      target: 'es2022',
      modulePreload: { polyfill: false },
      assetsInlineLimit: 0,
      sourcemap: false,
    },
    // `npm run preview` serves the build the way a host must: the policy as
    // a header on every response, the worker's script included.
    preview: { headers: { 'Content-Security-Policy': policy } },
    test: {
      environment: 'node',
      include: ['src/**/*.test.ts'],
    },
  };
});
