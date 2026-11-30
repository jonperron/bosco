import { existsSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { defineConfig, devices } from '@playwright/test';

// The repository root .env (DATABASE_URL) is read when present; the environment wins.
const rootEnv = fileURLToPath(new URL('../../.env', import.meta.url));
if (existsSync(rootEnv)) {
  process.loadEnvFile(rootEnv);
}

// shortcut: fixed ports (override with E2E_PORT; Google mode uses the next one); the servers fail
// fast if one is taken.
const port = Number(process.env['E2E_PORT'] ?? 4310);
const googlePort = port + 1;
const onCi = process.env['CI'] !== undefined;
// Local mode (the default) listens on 127.0.0.1 only and accepts only that origin.
const localUrl = `http://127.0.0.1:${port}`;
const googleUrl = `http://localhost:${googlePort}`;
// A fixed test master key, outside the repo: the e2e database keeps the manager key across runs,
// so every run must unwrap it with the same master key.
const masterKeyFile = path.join(mkdtempSync(path.join(tmpdir(), 'bosco-e2e-')), 'master-key');
writeFileSync(masterKeyFile, Buffer.alloc(32, 7).toString('base64'), { mode: 0o600 });

/**
 * Smoke tests against the app as it ships: the built API process serves the
 * built frontend on one port, under its real security headers (CSP). Run
 * `pnpm test:e2e` from the repo root: turbo builds web and api first.
 * Two servers on one database: local mode (the default) for every spec but
 * google.spec.ts, which runs against a Google-mode server.
 */
export default defineConfig({
  testDir: 'e2e',
  forbidOnly: onCi,
  reporter: onCi ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    trace: 'retain-on-failure',
  },
  projects: [
    {
      name: 'local',
      testIgnore: 'google.spec.ts',
      use: { ...devices['Desktop Chrome'], baseURL: localUrl },
    },
    {
      name: 'google',
      testMatch: 'google.spec.ts',
      use: { ...devices['Desktop Chrome'], baseURL: googleUrl },
    },
  ],
  // The API migrates DATABASE_URL at startup (root .env locally, a service database on CI).
  webServer: [
    {
      command: 'node ../api/dist/main.js',
      url: `${localUrl}/api/health`,
      env: {
        PORT: String(port),
        DATABASE_URL: process.env['DATABASE_URL'] ?? '',
        BOSCO_MODULES: 'career',
        BOSCO_MASTER_KEY_FILE: masterKeyFile,
      },
      reuseExistingServer: false,
    },
    {
      command: 'node ../api/dist/main.js',
      url: `${googleUrl}/api/health`,
      // Placeholders: Google discovery only happens at the first sign-in.
      env: {
        PORT: String(googlePort),
        DATABASE_URL: process.env['DATABASE_URL'] ?? '',
        GOOGLE_AUTH_ENABLED: 'true',
        GOOGLE_CLIENT_ID: 'e2e-client-id',
        GOOGLE_CLIENT_SECRET: 'e2e-client-secret',
        GOOGLE_WORKSPACE_DOMAIN: 'example.com',
        PUBLIC_URL: googleUrl,
      },
      reuseExistingServer: false,
    },
  ],
});
