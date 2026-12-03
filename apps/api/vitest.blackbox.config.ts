import { defineConfig } from 'vitest/config';

import integration from './vitest.integration.config.js';

// URL mode: the integration suite against a server started separately (BOSCO_API_URL), sharing
// its database (DATABASE_URL). See openwiki/workflows/black-box-api-tests.md.
if (!process.env['BOSCO_API_URL']) {
  throw new Error('BOSCO_API_URL is required, for example http://localhost:3000.');
}

/** Files that cannot run against a separately started server, each with its reason. */
const IN_PROCESS_ONLY = [
  // Talk to no server: database and in-process code only; test:integration runs them.
  'test/crypto/master-key-rotation.integration.test.ts',
  'test/crypto/master-key-startup.integration.test.ts',
  'test/modules/career-migration-upgrade.integration.test.ts',
  'test/modules/core-contract-audit.integration.test.ts',
  // Run docker pg_dump on a database the test builds and an in-process app.
  'test/baseline/baseline.integration.test.ts',
  // Build the app with options a running server does not take (version, webDist, apiDocs).
  'test/health.e2e.test.ts',
  'test/security-headers.e2e.test.ts',
  'test/web-serving.e2e.test.ts',
  // Mock the app module or spy on its logger.
  'test/validation.e2e.test.ts',
  'test/logger-levels.e2e.test.ts',
  // Need a server in local mode (GOOGLE_AUTH_ENABLED off), or without a master key.
  'test/auth/local-demo.integration.test.ts',
  'test/auth/local-mode.integration.test.ts',
  'test/gdpr/local-self-erasure.integration.test.ts',
  'test/crypto/no-master-key.integration.test.ts',
  // Register a test-only fixture module that a built server does not contain.
  'test/gdpr/person-erase.integration.test.ts',
  'test/gdpr/person-erase-reencrypt.integration.test.ts',
  'test/gdpr/person-export.integration.test.ts',
  'test/gdpr/retention.integration.test.ts',
  'test/modules/modules.integration.test.ts',
  'test/modules/module-jobs.integration.test.ts',
  // Restart the app between module configurations, or read its DI container.
  'test/backup/backup-restore.integration.test.ts',
  'test/modules/career-module.integration.test.ts',
  'test/modules/disabled-module-upgrade.integration.test.ts',
  'test/modules/example-notes.integration.test.ts',
];

// Spread, not mergeConfig: mergeConfig would append to the integration include list.
export default defineConfig({
  ...integration,
  test: {
    ...integration.test,
    include: ['test/**/*.integration.test.ts', 'test/**/*.e2e.test.ts'],
    exclude: IN_PROCESS_ONLY,
    globalSetup: ['test/blackbox-preflight.ts'],
    env: {
      ...integration.test?.env,
      BOSCO_API_URL: process.env['BOSCO_API_URL'],
      // Optional: the standalone stub issuer the server signs in through (auth tests).
      BOSCO_TEST_OIDC_ISSUER: process.env['BOSCO_TEST_OIDC_ISSUER'] ?? '',
    },
    // Every file seeds the one shared database: run them one at a time.
    fileParallelism: false,
    // The code under test runs in another process: coverage here would measure nothing.
    coverage: { enabled: false },
  },
});
