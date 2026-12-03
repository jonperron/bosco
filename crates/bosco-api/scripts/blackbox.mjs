// Runs the black-box files the Rust API serves so far against the bosco-api binary (URL mode).
// Usage: pnpm --filter @bosco/api-rs test:blackbox [-- --google]
// See openwiki/architecture/rust-api.md.
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath, URL } from 'node:url';

/* global fetch */

/** The apps/api files that run in URL mode against the routes ported to Rust. */
const FILES = [
  'test/health.e2e.test.ts',
  'test/security-headers.e2e.test.ts',
  'test/web-serving.e2e.test.ts',
];

/**
 * Google mode only: the auth file, filtered to the session routes. Their rows that need a
 * sign-in skip without BOSCO_TEST_OIDC_ISSUER; the login and callback rows are not ported yet.
 */
const AUTH_FILE = 'test/auth/auth.integration.test.ts';
const AUTH_ROUTES = '^(GET /api/auth/me|POST /api/auth/logout)';

const root = fileURLToPath(new URL('../../..', import.meta.url));
const google = process.argv.includes('--google');

// The server migrates and reads a throwaway database on the compose Postgres (DATABASE_URL,
// else the root .env), named for tests: the auth file empties it between files.
const rootEnv = path.join(root, '.env');
if (process.env.DATABASE_URL === undefined && existsSync(rootEnv)) process.loadEnvFile(rootEnv);
if (!process.env.DATABASE_URL) {
  console.error('DATABASE_URL is required: the compose Postgres (see .env.example).');
  process.exit(1);
}
const pg = createRequire(path.join(root, 'apps', 'api', 'package.json'))('pg');
const databaseName = `bosco_blackbox_${randomBytes(8).toString('hex')}`;
const databaseUrl = new URL(process.env.DATABASE_URL);
databaseUrl.pathname = `/${databaseName}`;

/** Runs one statement on the base database (create or drop the throwaway one). */
async function admin(statement) {
  const client = new pg.Client({ connectionString: process.env.DATABASE_URL });
  await client.connect();
  try {
    await client.query(statement);
  } finally {
    await client.end();
  }
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

const build = spawnSync('cargo', ['build', '--locked', '-p', 'bosco-api'], {
  cwd: root,
  stdio: 'inherit',
});
if (build.status !== 0) process.exit(build.status ?? 1);

await admin(`CREATE DATABASE "${databaseName}"`);
// No FORCE (testing.md): the server and the test pools are closed by then.
const dropDatabase = () => admin(`DROP DATABASE IF EXISTS "${databaseName}"`);

// The dot segment checks that deep links still work under one (~/.local, .claude/worktrees).
const scratch = mkdtempSync(path.join(tmpdir(), 'bosco-api-blackbox-'));
const webDist = path.join(scratch, '.web', 'dist');
mkdirSync(webDist, { recursive: true });
// Marks the directory as the runner's own: the tests overwrite files in it and refuse any other.
writeFileSync(path.join(webDist, '.bosco-blackbox-disposable'), '');

// Only these ambient variables reach the server: a stray validated setting cannot break the run.
const ALLOWED_AMBIENT = ['PATH', 'HOME', 'LANG', 'LC_ALL', 'TMPDIR', 'TZ'];
const ambient = Object.fromEntries(
  ALLOWED_AMBIENT.filter((key) => process.env[key] !== undefined).map((key) => [
    key,
    process.env[key],
  ]),
);

/** Starts the server on `port`; resolves `{ server, exited, url }` once it answers health. */
async function startServer(port) {
  const serverEnv = {
    ...ambient,
    PORT: String(port),
    WEB_DIST: webDist,
    DATABASE_URL: databaseUrl.href,
    HOST: '127.0.0.1',
    ...(google && {
      GOOGLE_AUTH_ENABLED: 'true',
      GOOGLE_CLIENT_ID: 'test-client-id',
      GOOGLE_CLIENT_SECRET: 'test-client-secret',
      GOOGLE_WORKSPACE_DOMAIN: 'example.test',
      PUBLIC_URL: 'http://localhost:3000',
    }),
  };
  // The scratch directory as working directory: no stray .env is read.
  const server = spawn(path.join(root, 'target', 'debug', 'bosco-api'), {
    cwd: scratch,
    env: serverEnv,
    stdio: 'inherit',
  });
  // `exit` fires once, with a code or a signal: keep the promise, never re-listen to the event.
  const exited = new Promise((resolve) => {
    server.once('exit', (code, signal) => resolve({ code, signal }));
  });
  let early;
  void exited.then((result) => {
    early = result;
  });
  const url = `http://127.0.0.1:${port}`;
  for (let attempt = 0; attempt < 100 && !early; attempt += 1) {
    try {
      // An answer after our own child died came from someone else on that port.
      if ((await fetch(`${url}/api/health`)).ok && !early) return { server, exited, url };
    } catch {
      // Not listening yet: try again.
    }
    await sleep(100);
  }
  if (!early) {
    server.kill('SIGKILL');
    await exited;
    rmSync(scratch, { recursive: true, force: true });
    await dropDatabase();
    throw new Error('bosco-api did not answer /api/health within 10 s');
  }
  return { failed: early };
}

// Another process can take the port between the probe and the bind: retry once on a new port.
let started = await startServer(await freePort());
if (started.failed) {
  console.error(`bosco-api exited early (${JSON.stringify(started.failed)}): retrying once`);
  started = await startServer(await freePort());
}
if (started.failed) {
  rmSync(scratch, { recursive: true, force: true });
  await dropDatabase();
  console.error(`bosco-api exited early (${JSON.stringify(started.failed)})`);
  process.exit(1);
}
const { server, exited, url } = started;

/** One vitest run in URL mode; its exit status. */
function vitest(args) {
  const run = spawnSync(
    'pnpm',
    [
      '--filter',
      '@bosco/api',
      'exec',
      'vitest',
      'run',
      '--coverage.enabled=false',
      // The files share one server, one database and one WEB_DIST: no concurrent fixture writes.
      '--no-file-parallelism',
      ...args,
    ],
    {
      cwd: root,
      stdio: 'inherit',
      env: {
        ...process.env,
        BOSCO_API_URL: url,
        BOSCO_BLACKBOX_WEB_DIST: webDist,
        DATABASE_URL: databaseUrl.href,
      },
    },
  );
  return run.status ?? 1;
}

let status = 1;
try {
  status = vitest(FILES);
  if (status === 0 && google) {
    status = vitest(['--config', 'vitest.integration.config.ts', '-t', AUTH_ROUTES, AUTH_FILE]);
  }
} finally {
  server.kill('SIGTERM');
  // A server that ignores SIGTERM for 5 s is killed.
  if ((await Promise.race([exited, sleep(5000, 'timeout')])) === 'timeout') {
    server.kill('SIGKILL');
    await exited;
  }
  rmSync(scratch, { recursive: true, force: true });
  await dropDatabase();
}
process.exit(status);
