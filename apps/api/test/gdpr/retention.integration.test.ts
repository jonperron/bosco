import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

import { generateMasterKey } from '@bosco/crypto';
import {
  appendAuditEntry,
  auditLog,
  managerAttachment,
  moduleRole,
  person,
  setUpModules,
  type Database,
} from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import { exampleNotesModule } from '@bosco/module-example-notes';
import { fixtureModule } from '@bosco/module-fixture';
import type { ModuleManifest } from '@bosco/module-sdk';
import type { INestApplication } from '@nestjs/common';
import { eq, sql } from 'drizzle-orm';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { RetentionService } from '@/gdpr/retention.service.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

// Retention (lot 8): the daily purge deletes audit entries past their period, erases people
// departed for their period through the GDPR erasure (core and every module), runs each module's
// purge hook, and traces every category with a system `purge` audit entry. Off purges nothing.

const ORIGIN = 'http://localhost:3000';
const DAY_MS = 24 * 3600 * 1000;
const daysAgo = (days: number) => new Date(Date.now() - days * DAY_MS);

// The fixture module is registered, disabled, set up; its purge hook records what it was given.
const purgeCalls: Date[] = [];
let failFixture = false;
const purgingFixture: ModuleManifest = {
  ...fixtureModule,
  gdprErase: async (personId, moduleDb) => {
    if (failFixture) throw new Error('simulated erase failure');
    await fixtureModule.gdprErase?.(personId, moduleDb);
  },
  purge: async (olderThan, moduleDb) => {
    if (failFixture) throw new Error('simulated purge failure');
    purgeCalls.push(olderThan);
    await moduleDb.execute(sql`select 1`);
    return 3;
  },
};
const REGISTERED = [exampleNotesModule, purgingFixture, careerModule];

const RETENTION_ON = {
  AUDIT_LOG_RETENTION_DAYS: '365',
  DEPARTED_PEOPLE_RETENTION_DAYS: '30',
  MODULE_RETENTION_DAYS: 'fixture:90',
  JOB_RETENTION_DAYS: '2',
};
const RETENTION_OFF = {
  AUDIT_LOG_RETENTION_DAYS: 'off',
  DEPARTED_PEOPLE_RETENTION_DAYS: 'off',
  MODULE_RETENTION_DAYS: 'fixture:off',
  JOB_RETENTION_DAYS: '2',
};

let url: string;
let db: Database;
let drop: () => Promise<void>;
let on: INestApplication;
let off: INestApplication;
let fixture: RightsFixture;
let keyDir: string;

async function startApp(settings: Record<string, string>): Promise<INestApplication> {
  Object.assign(process.env, settings);
  try {
    const app = await createApp({
      registeredModules: REGISTERED,
      enabledModules: ['example-notes'],
    });
    await startEnabledModules(app).catch(async (error: unknown) => {
      await app.close();
      throw error;
    });
    return app;
  } finally {
    for (const key of Object.keys(settings)) delete process.env[key];
  }
}

async function asModule(name: string, query: string, values: unknown[] = []) {
  const client = new pg.Client({ connectionString: moduleRole(url, name).connectionString });
  await client.connect();
  try {
    return (await client.query(query, values)).rows as unknown[];
  } finally {
    await client.end();
  }
}

const current = () => fixture.personIds.current ?? '';

/** A person `current` managed until `endedDaysAgo`, with an example-notes and a fixture note. */
async function departedPerson(name: string, endedDaysAgo: number): Promise<string> {
  const created = await request(on.getHttpServer())
    .post('/api/people')
    .set('Cookie', fixture.cookies.current)
    .set('Origin', ORIGIN)
    .send({ displayName: name, email: `${name}@example.test` })
    .expect(201);
  const id = (created.body as { id: string }).id;
  await request(on.getHttpServer())
    .post(`/api/modules/example-notes/people/${id}/notes`)
    .set('Cookie', fixture.cookies.current)
    .set('Origin', ORIGIN)
    .send({ text: 'note' })
    .expect(201);
  await asModule(
    'fixture',
    `insert into note (person_id, purpose, ciphertext) values ($1, 'p', '\\x00')`,
    [id],
  );
  await db
    .update(person)
    .set({ createdAt: daysAgo(400) })
    .where(eq(person.id, id));
  await db
    .update(managerAttachment)
    .set({ startedAt: daysAgo(400), endedAt: daysAgo(endedDaysAgo) })
    .where(eq(managerAttachment.personId, id));
  return id;
}

const exists = async (id: string) =>
  (await db.select().from(person).where(eq(person.id, id))).length === 1;
const moduleRowsOf = async (id: string) =>
  (await asModule('example-notes', 'select id from note where person_id = $1', [id])).length +
  (await asModule('fixture', 'select id from note where person_id = $1', [id])).length;
const purgeEntries = () => db.select().from(auditLog).where(eq(auditLog.action, 'purge'));

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-retention-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  await setUpModules(db, url, [fixtureModule, careerModule]);
  on = await startApp(RETENTION_ON);
  off = await startApp(RETENTION_OFF);
});

afterAll(async () => {
  await on?.close();
  await off?.close();
  await drop?.();
  delete process.env['BOSCO_MASTER_KEY_FILE'];
  if (keyDir) rmSync(keyDir, { recursive: true, force: true });
});

beforeEach(async () => {
  await asModule('example-notes', 'delete from note');
  await asModule('fixture', 'delete from note');
  fixture = await buildRightsFixture(db);
  await db.delete(auditLog);
  await on.get(ManagerKeysService).create(current());
  purgeCalls.length = 0;
  failFixture = false;
});

describe('retention purge', () => {
  it('deletes only the audit entries past the period, and none when off', async () => {
    await appendAuditEntry(db, { actorPersonId: current(), action: 'export' });
    await db.update(auditLog).set({ occurredAt: daysAgo(366) });
    await appendAuditEntry(db, { actorPersonId: current(), action: 'export' });
    await off.get(RetentionService).purge();
    expect(await db.select().from(auditLog)).toHaveLength(2);
    await on.get(RetentionService).purge();
    const kept = await db.select().from(auditLog).where(eq(auditLog.action, 'export'));
    expect(kept).toHaveLength(1);
    expect(kept[0]?.occurredAt.getTime()).toBeGreaterThan(daysAgo(1).getTime());
  });

  it('erases people departed past the period, core and modules, and keeps the others', async () => {
    const departed = await departedPerson('departed', 31);
    const recent = await departedPerson('recent', 29);
    await off.get(RetentionService).purge();
    expect(await exists(departed)).toBe(true);
    await on.get(RetentionService).purge();
    expect(await exists(departed)).toBe(false);
    expect(await moduleRowsOf(departed)).toBe(0);
    const attachments = await db
      .select()
      .from(managerAttachment)
      .where(eq(managerAttachment.personId, departed));
    expect(attachments).toHaveLength(0);
    expect(await exists(recent)).toBe(true);
    expect(await moduleRowsOf(recent)).toBe(2);
    // Managed now (the target) or holding an account (the managers): kept.
    expect(await exists(fixture.targetId)).toBe(true);
    expect(await exists(fixture.personIds.previous ?? '')).toBe(true);
    const erase = await db.select().from(auditLog).where(eq(auditLog.action, 'erase'));
    expect(erase).toEqual([
      expect.objectContaining({ actorPersonId: null, subjectPersonId: departed }),
    ]);
  });

  it('never lists a person who still manages someone, account or not', async () => {
    const manager = await departedPerson('manager', 60);
    const report = await departedPerson('report', 60);
    // No account, no manager of their own, but a current report: a manager, kept.
    await db.insert(managerAttachment).values({ personId: report, managerId: manager });
    await on.get(RetentionService).purge();
    expect(await exists(manager)).toBe(true);
    expect(await exists(report)).toBe(true);
    const entries = await purgeEntries();
    expect(entries.map((entry) => entry.purpose)).toContain('departed-people erased=0');
  });

  it('writes one system purge entry per category, counts only, and is idempotent', async () => {
    await departedPerson('departed', 31);
    await on.get(RetentionService).purge();
    await on.get(RetentionService).purge();
    const entries = await purgeEntries();
    for (const entry of entries) {
      expect(entry).toMatchObject({ actorPersonId: null, subjectPersonId: null });
    }
    expect(entries.map((entry) => [entry.module, entry.purpose]).sort()).toEqual(
      [
        [null, 'audit-log deleted=0'],
        [null, 'audit-log deleted=0'],
        [null, 'departed-people erased=1'],
        [null, 'departed-people erased=0'],
        ['fixture', 'module deleted=3'],
        ['fixture', 'module deleted=3'],
      ].sort(),
    );
    await off.get(RetentionService).purge();
    expect(await purgeEntries()).toHaveLength(entries.length);
  });

  it('counts a failing module, in the erasure and in its purge, and goes on', async () => {
    const departed = await departedPerson('departed', 31);
    failFixture = true;
    await expect(on.get(RetentionService).purge()).rejects.toThrow(/at least one category/);
    expect(await exists(departed)).toBe(true);
    const entries = await purgeEntries();
    expect(entries.map((entry) => entry.purpose).sort()).toEqual([
      'audit-log deleted=0',
      'departed-people erased=0 erasure_incomplete=1',
      'module failed=error',
    ]);
  });

  it('runs the purge hook of a module with a retention, with its cutoff', async () => {
    const before = Date.now();
    await on.get(RetentionService).purge();
    expect(purgeCalls).toHaveLength(1);
    const cutoff = purgeCalls[0]?.getTime() ?? 0;
    expect(cutoff).toBeGreaterThanOrEqual(before - 90 * DAY_MS);
    expect(cutoff).toBeLessThanOrEqual(Date.now() - 90 * DAY_MS);
    await off.get(RetentionService).purge();
    expect(purgeCalls).toHaveLength(1);
  });

  it('refuses to start when a module with a retention has no purge hook', async () => {
    await expect(
      startApp({ ...RETENTION_OFF, MODULE_RETENTION_DAYS: 'career:30' }),
    ).rejects.toThrow(/MODULE_RETENTION_DAYS names modules that have no purge hook: career/);
  });

  it('schedules the purge once a day, once whatever the number of starts', async () => {
    const schedules = await db.execute(sql`select name, cron from pgboss.schedule`);
    expect(schedules.rows).toEqual([{ name: 'bosco-core.retention-purge', cron: '0 3 * * *' }]);
  });

  it('keeps finished pg-boss jobs for JOB_RETENTION_DAYS only', async () => {
    const queues = await db.execute(
      sql`select name, deletion_seconds from pgboss.queue where name like 'bosco-%' order by name`,
    );
    expect(queues.rows).toEqual([
      { name: 'bosco-core.retention-purge', deletion_seconds: 2 * 24 * 3600 },
      { name: 'bosco-module.example-notes', deletion_seconds: 2 * 24 * 3600 },
    ]);
  });
});
