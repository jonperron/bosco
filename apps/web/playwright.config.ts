import { existsSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { defineConfig, devices } from '@playwright/test';

import { RUST_ONLY_MODULES, rustBackend } from './e2e/backends';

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

const databaseUrl = process.env['DATABASE_URL'] ?? '';
const local = {
  PORT: String(port),
  DATABASE_URL: databaseUrl,
  BOSCO_MODULES: 'career',
  BOSCO_MASTER_KEY_FILE: masterKeyFile,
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
const nestCommand = 'node ../api/dist/main.js';
const rustCommand = '../../target/debug/bosco-api';

// The API migrates DATABASE_URL at startup (root .env locally, a service database on CI).
const nestOnly = [
  { command: nestCommand, url: `${localUrl}/api/health`, env: local, reuseExistingServer: false },
  { command: nestCommand, url: `${googleUrl}/api/health`, env: google, reuseExistingServer: false },
];

/**
 * Nest, then Rust, then the proxy on the public port. Both servers migrate at startup (Rust
 * under an advisory lock); Nest goes first so that its job queue schema exists when Rust queues
 * module events. shortcut: the internal ports are fixed (E2E_PORT + 2 to + 5).
 */
function mixed(env: typeof local | typeof google, nestPort: number) {
  const publicPort = env.PORT;
  const rustPort = nestPort + 1;
  const internal = (command: string, internalPort: number, extra = {}) => ({
    command,
    url: `http://127.0.0.1:${internalPort}/api/health`,
    env: { ...env, PORT: String(internalPort), HOST: '127.0.0.1', ...extra },
    reuseExistingServer: false,
  });
  // The proxy sends every module route to Rust, which also enables the Rust-only modules. The
  // Google servers enable no module (no BOSCO_MODULES).
  const rustModules =
    'BOSCO_MODULES' in env
      ? { BOSCO_MODULES: [env.BOSCO_MODULES, ...RUST_ONLY_MODULES].join(',') }
      : {};
  return [
    internal(nestCommand, nestPort),
    internal(rustCommand, rustPort, rustModules),
    {
      command: `node e2e/mixed-proxy.ts ${publicPort} ${nestPort} ${rustPort}`,
      url: `${env === local ? localUrl : googleUrl}/api/health`,
      reuseExistingServer: false,
    },
  ];
}

/**
 * Smoke tests against the app as it ships: the built API process serves the
 * built frontend on one port, under its real security headers (CSP). Run
 * `pnpm test:e2e` from the repo root: turbo builds web and api first.
 * Two servers on one database: local mode (the default) for every spec but
 * google.spec.ts, which runs against a Google-mode server.
 * E2E_BACKEND=rust (lot R4 mixed running): each public port is a proxy (e2e/mixed-proxy.ts) that
 * sends the ported routes to the Rust API (`cargo build -p bosco-api` first) and the rest to Nest,
 * both on internal ports and on the same database.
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
      // person's request 404 there: the erase runs once the other local specs are done.
      name: 'local-erase',
      testMatch: 'people-export.spec.ts',
      dependencies: ['local'],
      use: { ...devices['Desktop Chrome'], baseURL: localUrl },
    },
    {
      name: 'google',
      testMatch: 'google.spec.ts',
      use: { ...devices['Desktop Chrome'], baseURL: googleUrl },
    },
  ],
  webServer: rustBackend ? [...mixed(local, port + 2), ...mixed(google, port + 4)] : nestOnly,
});
