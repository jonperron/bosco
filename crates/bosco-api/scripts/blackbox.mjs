// Runs the black-box files the Rust API serves so far against the bosco-api binary (URL mode).
// Usage: pnpm --filter @bosco/api-rs test:blackbox [-- --google]
// See openwiki/architecture/rust-api.md.
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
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

const root = fileURLToPath(new URL('../../..', import.meta.url));
const google = process.argv.includes('--google');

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
    // Step 1 opens no connection: any well-formed URL starts the server.
    DATABASE_URL: 'postgres://blackbox:blackbox@db.invalid:5432/bosco_blackbox',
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
  console.error(`bosco-api exited early (${JSON.stringify(started.failed)})`);
  process.exit(1);
}
const { server, exited, url } = started;

let status = 1;
try {
  const run = spawnSync(
    'pnpm',
    [
      '--filter',
      '@bosco/api',
      'exec',
      'vitest',
      'run',
      '--coverage.enabled=false',
      // The files share one server and one WEB_DIST: no concurrent fixture writes.
      '--no-file-parallelism',
      ...FILES,
    ],
    {
      cwd: root,
      stdio: 'inherit',
      env: { ...process.env, BOSCO_API_URL: url, BOSCO_BLACKBOX_WEB_DIST: webDist },
    },
  );
  status = run.status ?? 1;
} finally {
  server.kill('SIGTERM');
  // A server that ignores SIGTERM for 5 s is killed.
  if ((await Promise.race([exited, sleep(5000, 'timeout')])) === 'timeout') {
    server.kill('SIGKILL');
    await exited;
  }
  rmSync(scratch, { recursive: true, force: true });
}
process.exit(status);
