// Runs the black-box files the Rust API serves so far against the bosco-api binary (URL mode).
// Usage: pnpm --filter @bosco/api-rs test:blackbox [-- --google]
// --google also runs the sign-in tests, signing in through the standalone stub issuer.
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
 * Google mode only: they sign in through the stub issuer (the people and teams fixtures with
 * session cookies), against the server's database.
 */
const GOOGLE_FILES = [
  'test/auth/auth.integration.test.ts',
  'test/crypto/manager-keys.integration.test.ts',
  // Compares the export with the snapshot the Nest run wrote (lot R5 step 4c).
  'test/gdpr/career-export.integration.test.ts',
  'test/gdpr/person-export.integration.test.ts',
  'test/modules/career-objectives.integration.test.ts',
  'test/modules/career-one-on-ones.integration.test.ts',
  'test/modules/career-paths.integration.test.ts',
  'test/modules/career-plan-builder.integration.test.ts',
  'test/modules/career-profile.integration.test.ts',
  'test/modules/career-training-plan.integration.test.ts',
  'test/people/people.integration.test.ts',
  'test/people/people-import.integration.test.ts',
  'test/teams/teams.integration.test.ts',
];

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

// The stub issuer override (BOSCO_TEST_OIDC_ISSUER) is compiled only with this feature.
const cargoBuild = ['build', '--locked', '-p', 'bosco-api', '--features', 'test-issuer'];
const build = spawnSync('cargo', cargoBuild, {
  cwd: root,
  stdio: 'inherit',
});
if (build.status !== 0) process.exit(build.status ?? 1);

await admin(`CREATE DATABASE "${databaseName}"`);
// No FORCE (testing.md): the server and the test pools are closed by then.
const dropDatabase = () => admin(`DROP DATABASE IF EXISTS "${databaseName}"`);

// The modules' pg-boss queues, as Nest's ModuleJobs.start creates them: a handover queues
// person.handed-over in them. Nest's workers run module jobs until lot R6; here none runs.
const queues = spawnSync(
  process.execPath,
  [
    '--input-type=module',
    '-e',
    `import { PgBoss } from 'pg-boss';
     const boss = new PgBoss({ connectionString: process.argv[1], schema: 'pgboss', max: 2 });
     boss.on('error', (error) => { console.error(error); process.exitCode = 1; });
     await boss.start();
     for (const name of ['career', 'example-notes']) await boss.createQueue('bosco-module.' + name);
     await boss.stop({ graceful: false });`,
    databaseUrl.href,
  ],
  { cwd: path.join(root, 'apps', 'api'), stdio: 'inherit' },
);
if (queues.status !== 0) {
  await dropDatabase();
  process.exit(queues.status ?? 1);
}

/** Polls `url` until it answers 2xx, for at most 10 s. */
async function waitFor(url, isAlive) {
  for (let attempt = 0; attempt < 100 && isAlive(); attempt += 1) {
    try {
      if ((await fetch(url)).ok) return true;
    } catch {
      // Not listening yet: try again.
    }
    await sleep(100);
  }
  return false;
}

/** The standalone stub issuer on a free loopback port; resolves once discovery answers. */
async function startStubIssuer() {
  const issuer = `http://127.0.0.1:${await freePort()}`;
  const stub = spawn(
    process.execPath,
    ['--disable-warning=MODULE_TYPELESS_PACKAGE_JSON', 'test/auth/stub-issuer.ts'],
    {
      cwd: path.join(root, 'apps', 'api'),
      env: { ...ambient, BOSCO_TEST_OIDC_ISSUER: issuer },
      stdio: 'inherit',
    },
  );
  let alive = true;
  const exited = new Promise((resolve) => {
    stub.once('exit', () => {
      alive = false;
      resolve();
    });
  });
  if (!(await waitFor(`${issuer}/.well-known/openid-configuration`, () => alive))) {
    stub.kill('SIGKILL');
    await exited;
    throw new Error('the stub issuer did not answer within 10 s');
  }
  const stop = async () => {
    stub.kill('SIGTERM');
    if ((await Promise.race([exited, sleep(5000, 'timeout')])) === 'timeout') {
      stub.kill('SIGKILL');
      await exited;
    }
  };
  return { issuer, stop };
}

// The dot segment checks that deep links still work under one (~/.local, .claude/worktrees).
const scratch = mkdtempSync(path.join(tmpdir(), 'bosco-api-blackbox-'));
const webDist = path.join(scratch, '.web', 'dist');
mkdirSync(webDist, { recursive: true });
// Marks the directory as the runner's own: the tests overwrite files in it and refuse any other.
writeFileSync(path.join(webDist, '.bosco-blackbox-disposable'), '');

// A throwaway master key, as an install mounts one: the server encrypts under it and the
// manager-key file reads it (same BOSCO_MASTER_KEY_FILE) to check what the server stored.
const masterKeyFile = path.join(scratch, 'master-key');
writeFileSync(masterKeyFile, randomBytes(32).toString('base64'), { mode: 0o600 });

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
    BOSCO_MASTER_KEY_FILE: masterKeyFile,
    // As the URL-mode suite requires (openwiki/workflows/black-box-api-tests.md).
    BOSCO_MODULES: 'career,example-notes',
    BOSCO_CURRENCY: 'CHF',
    ...(google && {
      NODE_ENV: 'test',
      BOSCO_TEST_OIDC_ISSUER: stubIssuer.issuer,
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
    await teardown();
    rmSync(scratch, { recursive: true, force: true });
    await dropDatabase();
    throw new Error('bosco-api did not answer /api/health within 10 s');
  }
  return { failed: early };
}

let stubIssuer;
/** Everything Google mode set up, torn down after the server stopped. */
async function teardown() {
  await stubIssuer?.stop();
}
if (google) {
  try {
    stubIssuer = await startStubIssuer();
  } catch (error) {
    rmSync(scratch, { recursive: true, force: true });
    await dropDatabase();
    throw error;
  }
}

// Another process can take the port between the probe and the bind: retry once on a new port.
let started = await startServer(await freePort());
if (started.failed) {
  console.error(`bosco-api exited early (${JSON.stringify(started.failed)}): retrying once`);
  started = await startServer(await freePort());
}
if (started.failed) {
  await teardown();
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
      // DATABASE_URL from the environment: the Google files seed the server's database.
      '--config',
      'vitest.integration.config.ts',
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
        // No pg-boss worker runs the queued module jobs: Nest's do until lot R6.
        BOSCO_TEST_NO_JOB_WORKER: '1',
        DATABASE_URL: databaseUrl.href,
        BOSCO_MASTER_KEY_FILE: masterKeyFile,
        ...(google && {
          BOSCO_TEST_OIDC_ISSUER: stubIssuer.issuer,
        }),
      },
    },
  );
  return run.status ?? 1;
}

let status = 1;
try {
  status = vitest(google ? [...FILES, ...GOOGLE_FILES] : FILES);
} finally {
  server.kill('SIGTERM');
  // A server that ignores SIGTERM for 5 s is killed.
  if ((await Promise.race([exited, sleep(5000, 'timeout')])) === 'timeout') {
    server.kill('SIGKILL');
    await exited;
  }
  await teardown();
  rmSync(scratch, { recursive: true, force: true });
  await dropDatabase();
}
process.exit(status);
