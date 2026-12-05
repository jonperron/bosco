import { defineConfig } from 'vitest/config';

// The integration suite against a server started separately (BOSCO_API_URL), sharing its
// database (DATABASE_URL). Run it through `pnpm test:integration` (scripts/blackbox.mjs), which
// builds and starts the Rust binary. See openwiki/workflows/black-box-api-tests.md.
if (!process.env['BOSCO_API_URL']) {
  throw new Error('BOSCO_API_URL is required: run the suite through pnpm test:integration.');
}

export default defineConfig({
  test: {
    environment: 'node',
    include: ['test/**/*.integration.test.ts', 'test/**/*.e2e.test.ts'],
    globalSetup: ['test/blackbox-preflight.ts'],
    env: {
      BOSCO_API_URL: process.env['BOSCO_API_URL'],
      DATABASE_URL: process.env['DATABASE_URL'] ?? '',
      // Optional: the standalone stub issuer the server signs in through (auth tests).
      BOSCO_TEST_OIDC_ISSUER: process.env['BOSCO_TEST_OIDC_ISSUER'] ?? '',
    },
    // Every file seeds the one shared database: run them one at a time.
    fileParallelism: false,
    testTimeout: 30_000,
    hookTimeout: 30_000,
    // The code under test runs in another process: coverage here would measure nothing.
    coverage: { enabled: false },
  },
});
