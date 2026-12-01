import { spawnSync, type SpawnSyncReturns } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import { generateMasterKey } from '@bosco/crypto';
import {
  createDatabase,
  createManagedPerson,
  createSession,
  moduleRole,
  runMigrations,
  seedDemoData,
  upsertAccountFromOidc,
  type Database,
} from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { startEnabledModules } from '@/modules/modules.module.js';

// The operator scripts end to end, on their own compose Postgres: seed and write an encrypted
// note, back up, lose the volume, restore into a fresh container, and read the note again.

const ROOT = fileURLToPath(new URL('../../../../', import.meta.url));
const PROJECT = `bosco-backup-test-${randomUUID().slice(0, 8)}`;
const ORIGIN = 'http://localhost:3000';
const MODULES = ['example-notes'];
const NOTE_TEXT = 'Wants to lead the next migration';
const ROUND_TRIP_TIMEOUT_MS = 240_000;

// Its own compose project, on a free loopback port: the developer's database is never touched.
// The credentials are set too, so a developer's .env cannot change them under the test.
const ENV = {
  ...process.env,
  COMPOSE_PROJECT_NAME: PROJECT,
  POSTGRES_PORT: '0',
  POSTGRES_USER: 'bosco',
  POSTGRES_PASSWORD: 'bosco',
  POSTGRES_DB: 'bosco',
};
const ORIGINAL_DATABASE_URL = process.env['DATABASE_URL'];

let workDir: string;
const apps: INestApplication[] = [];
const databases: Database[] = [];

function run(command: string, args: readonly string[]): SpawnSyncReturns<string> {
  return spawnSync(command, args, { cwd: ROOT, env: ENV, encoding: 'utf8' });
}

function mustRun(command: string, args: readonly string[]): string {
  const result = run(command, args);
  if (result.status !== 0) {
    const reason = result.error?.message ?? result.stderr;
    throw new Error(`${command} ${args.join(' ')} failed: ${reason}`);
  }
  return result.stdout;
}

/** Starts the compose Postgres on an empty volume and returns its connection string. */
function freshPostgres(): string {
  mustRun('docker', ['compose', 'up', '--detach', '--wait', 'postgres']);
  const published = mustRun('docker', ['compose', 'port', 'postgres', '5432']).trim();
  const port = published.slice(published.lastIndexOf(':') + 1);
  return `postgres://bosco:bosco@127.0.0.1:${port}/bosco`;
}

function connect(url: string): Database {
  const db = createDatabase(url);
  databases.push(db);
  return db;
}

async function startApp(url: string): Promise<INestApplication> {
  process.env['DATABASE_URL'] = url;
  const app = await createApp({ enabledModules: MODULES });
  apps.push(app);
  await startEnabledModules(app);
  return app;
}

async function closeAll(): Promise<void> {
  for (const app of apps.splice(0)) await app.close();
  for (const db of databases.splice(0)) await db.$client.end();
}

/**
 * pool.end() and app.close() return before their sockets close, and dropdb refuses a database
 * that still has a backend: wait until the last one is gone, as an operator stops the app.
 */
async function waitForNoClients(): Promise<void> {
  const deadline = Date.now() + 10_000;
  const query =
    'select count(*) from pg_stat_activity' +
    ' where datname = current_database() and pid <> pg_backend_pid()';
  for (;;) {
    const sessions = mustRun('docker', [
      'compose',
      'exec',
      '-T',
      'postgres',
      'psql',
      '--username=bosco',
      '--dbname=bosco',
      '--tuples-only',
      '--no-align',
      `--command=${query}`,
    ]).trim();
    if (sessions === '0') return;
    if (Date.now() > deadline) throw new Error(`${sessions} clients still connected`);
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

/** Exact row count of every table outside the system schemas, keyed by `schema.table`. */
async function rowCounts(db: Database): Promise<Record<string, number>> {
  const tables = await db.execute<{ name: string }>(
    sql`select format('%I.%I', schemaname, tablename) as name from pg_tables
      where schemaname not in ('pg_catalog', 'information_schema') order by 1`,
  );
  const counts: Record<string, number> = {};
  for (const { name } of tables.rows) {
    const result = await db.execute<{ count: number }>(
      sql`select count(*)::int as count from ${sql.raw(name)}`,
    );
    counts[name] = result.rows[0]?.count ?? -1;
  }
  return counts;
}

const notesOf = (personId: string) => `/api/modules/example-notes/people/${personId}/notes`;

beforeAll(async () => {
  workDir = mkdtempSync(path.join(tmpdir(), 'bosco-backup-'));
  const keyFile = path.join(workDir, 'master-key');
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  const key = await generateMasterKey();
  writeFileSync(keyFile, Buffer.from(key).toString('base64'), { mode: 0o600 });
});

afterAll(async () => {
  try {
    await closeAll();
  } finally {
    run('docker', ['compose', 'down', '--volumes', '--timeout', '0']);
    if (ORIGINAL_DATABASE_URL === undefined) delete process.env['DATABASE_URL'];
    else process.env['DATABASE_URL'] = ORIGINAL_DATABASE_URL;
    delete process.env['BOSCO_MASTER_KEY_FILE'];
    if (workDir) rmSync(workDir, { recursive: true, force: true });
  }
}, 60_000);

describe('backup and restore scripts', () => {
  it(
    'restore a dump into a fresh Postgres that the API reopens with its notes',
    async () => {
      // An install in use: migrated, seeded, a manager with a key and an encrypted 1:1 note.
      const sourceUrl = freshPostgres();
      const source = connect(sourceUrl);
      await runMigrations(source);
      await seedDemoData(source);
      const app = await startApp(sourceUrl);
      const account = await upsertAccountFromOidc(source, {
        subject: 'sub-backup',
        email: 'backup@example.test',
        displayName: 'Backup Manager',
      });
      if (account.personId === null) throw new Error('sign-in linked no person');
      const session = await createSession(source, account.id, 3600);
      const cookie = `__Host-bosco_session=${session.token}`;
      const report = await createManagedPerson(source, account.personId, {
        displayName: 'Robin',
        email: 'robin@example.test',
      });
      await app.get(ManagerKeysService).create(account.personId);
      const added = await request(app.getHttpServer())
        .post(notesOf(report.id))
        .set('Cookie', cookie)
        .set('Origin', ORIGIN)
        .send({ text: NOTE_TEXT })
        .expect(201);
      const ciphertext = await source.execute<{ readable: boolean }>(
        sql`select position(${NOTE_TEXT}::bytea in ciphertext) > 0 as readable
          from module_example_notes.note`,
      );
      expect(ciphertext.rows).toEqual([{ readable: false }]);
      await closeAll();
      const before = await rowCounts(connect(sourceUrl));
      await closeAll();

      // Back up: one timestamped dump, readable by its owner only, and the master key reminder.
      const backupDir = path.join(workDir, 'backups');
      const backup = run('sh', ['scripts/backup.sh', backupDir]);
      expect(backup.status, backup.stderr).toBe(0);
      expect(backup.stderr).toMatch(/master key file/i);
      const dumps = readdirSync(backupDir);
      expect(dumps).toHaveLength(1);
      expect(dumps[0]).toMatch(/^bosco-\d{8}T\d{6}Z\.dump$/);
      const dumpFile = path.join(backupDir, dumps[0] ?? '');
      expect(statSync(dumpFile).mode & 0o777).toBe(0o600);

      // Disaster: the volume is gone, and the module roles with it (roles are cluster-wide).
      mustRun('docker', ['compose', 'down', '--volumes', '--timeout', '0']);
      const restoredUrl = freshPostgres();
      const role = moduleRole(restoredUrl, 'example-notes').role;
      const restore = run('sh', ['scripts/restore.sh', dumpFile]);
      expect(restore.status, restore.stderr).toBe(0);
      expect(await rowCounts(connect(restoredUrl))).toEqual(before);
      await closeAll();

      // A marker table stands for data written since: a plain restore over it is refused.
      const live = connect(restoredUrl);
      await live.execute(sql`create table public.written_after_restore (id int)`);
      const withMarker = await rowCounts(live);
      await closeAll();
      const refused = run('sh', ['scripts/restore.sh', dumpFile]);
      expect(refused.status).toBe(1);
      expect(refused.stderr).toMatch(/not empty/);
      expect(await rowCounts(connect(restoredUrl))).toEqual(withMarker);
      await closeAll();
      // A damaged dump is caught before --force drops anything.
      const truncated = path.join(workDir, 'truncated.dump');
      const bytes = readFileSync(dumpFile);
      writeFileSync(truncated, bytes.subarray(0, Math.floor(bytes.length / 2)), { mode: 0o600 });
      await waitForNoClients();
      const damaged = run('sh', ['scripts/restore.sh', '--force', truncated]);
      expect(damaged.status).not.toBe(0);
      expect(damaged.stderr).toMatch(/pg_restore: error/);
      expect(await rowCounts(connect(restoredUrl))).toEqual(withMarker);
      await closeAll();
      // Forced, a good dump replaces the database: the marker is gone.
      await waitForNoClients();
      const forced = run('sh', ['scripts/restore.sh', '--force', dumpFile]);
      expect(forced.status, forced.stderr).toBe(0);
      const restored = connect(restoredUrl);
      expect(await rowCounts(restored)).toEqual(before);

      // The API starts on it, gives the module role its login back, and decrypts the note with
      // the same master key: the module reads its own tables as its own role.
      const loginOf = async () =>
        (
          await restored.execute<{ rolcanlogin: boolean }>(
            sql`select rolcanlogin from pg_roles where rolname = ${role}`,
          )
        ).rows;
      expect(await loginOf()).toEqual([{ rolcanlogin: false }]);
      const reopened = await startApp(restoredUrl);
      expect(await loginOf()).toEqual([{ rolcanlogin: true }]);
      const listed = await request(reopened.getHttpServer())
        .get(notesOf(report.id))
        .set('Cookie', cookie)
        .expect(200);
      expect(listed.body).toEqual([added.body]);
    },
    ROUND_TRIP_TIMEOUT_MS,
  );
});
