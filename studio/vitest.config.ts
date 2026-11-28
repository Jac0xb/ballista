// Ballista Studio test config.
//
// Studio has zero installed dependencies of its own: Vitest is borrowed (read-only) from the
// sibling SDK package at `../clients/js/node_modules/vitest`. Test files import from `'vitest'`,
// which is aliased here to that installation so Vite's resolver never needs a local node_modules.
// The optional SDK differential test reads `../clients/js/src` the same way the SDK's own tests do.
const vitestEntry = new URL('../clients/js/node_modules/vitest/dist/index.js', import.meta.url).pathname;
const sdkEntry = new URL('../clients/js/src/index.ts', import.meta.url).pathname;
const sdkKitEntry = new URL('../clients/js/src/kit.ts', import.meta.url).pathname;

export default {
  root: new URL('.', import.meta.url).pathname,
  // Keep Vite/Vitest caches out of the source tree (no studio/node_modules is ever created).
  cacheDir: '/tmp/ballista-studio-vite-cache',
  resolve: {
    alias: [
      { find: /^vitest$/, replacement: vitestEntry },
      { find: /^@jac0xb\/ballista\/kit$/, replacement: sdkKitEntry },
      { find: /^@jac0xb\/ballista$/, replacement: sdkEntry },
    ],
  },
  test: {
    include: ['test/**/*.test.ts'],
    environment: 'node',
    testTimeout: 60_000,
  },
};
