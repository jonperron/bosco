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

// shortcut: fixed ports (override with E2E_PORT; Google mode uses the next one, the erase spec
// the one after); the servers fail fast if one is taken.
const port = Number(process.env['E2E_PORT'] ?? 4310);
const googlePort = port + 1;
const erasePort = port + 2;
const onCi = process.env['CI'] !== undefined;
// Local mode (the default) listens on 127.0.0.1 only and accepts only that origin.
const localUrl = `http://127.0.0.1:${port}`;
const eraseUrl = `http://127.0.0.1:${erasePort}`;
const googleUrl = `http://localhost:${googlePort}`;
// A fixed test master key, outside the repo: the e2e database keeps the manager key across runs,
// so every run must unwrap it with the same master key.
const masterKeyFile = path.join(mkdtempSync(path.join(tmpdir(), 'bosco-e2e-')), 'master-key');
writeFileSync(masterKeyFile, Buffer.alloc(32, 7).toString('base64'), { mode: 0o600 });

const databaseUrl = process.env['DATABASE_URL'] ?? '';
// surveys.spec.ts runs an SMTP sink on this loopback port while it needs the mails.
const smtpPort = Number(process.env['E2E_SMTP_PORT'] ?? 2525);
const local = {
  PORT: String(port),
  DATABASE_URL: databaseUrl,
  BOSCO_MODULES: 'career,tasks,surveys,budget,dora,feeds',
  BOSCO_MASTER_KEY_FILE: masterKeyFile,
  SMTP_URL: `smtp://127.0.0.1:${smtpPort}`,
  SMTP_FROM: 'Bosco <bosco@example.com>',
};
// Placeholders: Google discovery only happens at the first sign-in.
const google = {
  PORT: String(googlePort),
  DATABASE_URL: databaseUrl,
  GOOGLE_AUTH_ENABLED: 'true',
  GOOGLE_CLIENT_ID: 'e2e-client-id',
  GOOGLE_CLIENT_SECRET: 'e2e-client-secret',
  GOOGLE_WORKSPACE_DOMAIN: 'example.com',
  PUBLIC_URL: googleUrl,
};
// Built by turbo before the run (@bosco/api-rs#build). The API migrates DATABASE_URL at startup
// (root .env locally, a service database on CI).
const apiCommand = '../../target/debug/bosco-api';

/**
 * Smoke tests against the app as it ships: the built API process serves the
 * built frontend on one port, under its real security headers (CSP). Run
 * `pnpm test:e2e` from the repo root: turbo builds web and the Rust API first.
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
      testIgnore: ['google.spec.ts', 'people-export.spec.ts'],
      use: { ...devices['Desktop Chrome'], baseURL: localUrl },
    },
    {
      // Erasing a person while another worker's home page loads 1:1s per person answers that
      // person's request 404 there: the erase runs once the other local specs are done. Its own
      // server, so the local specs' writes do not spend its per-manager write limit (60/min).
      name: 'local-erase',
      testMatch: 'people-export.spec.ts',
      dependencies: ['local'],
      use: { ...devices['Desktop Chrome'], baseURL: eraseUrl },
    },
    {
      name: 'google',
      testMatch: 'google.spec.ts',
      use: { ...devices['Desktop Chrome'], baseURL: googleUrl },
    },
  ],
  webServer: [
    { command: apiCommand, url: `${localUrl}/api/health`, env: local, reuseExistingServer: false },
    {
      command: apiCommand,
      url: `${eraseUrl}/api/health`,
      env: { ...local, PORT: String(erasePort) },
      reuseExistingServer: false,
    },
    {
      command: apiCommand,
      url: `${googleUrl}/api/health`,
      env: google,
      reuseExistingServer: false,
    },
  ],
});
