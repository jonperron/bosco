import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { sql } from 'drizzle-orm';
import { migrate } from 'drizzle-orm/node-postgres/migrator';
import { afterEach, describe, expect, it } from 'vitest';
import { upsertAccountFromOidc } from '../src/accounts.js';
import { createDatabase, type Database } from '../src/client.js';
import { migrationsFolder, runMigrations } from '../src/migrate.js';
import { managerKey } from '../src/schema.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

const journal = JSON.parse(readFileSync(join(migrationsFolder, 'meta/_journal.json'), 'utf8')) as {
  entries: { tag: string }[];
};
const cleanups: (() => Promise<void>)[] = [];

afterEach(async () => {
  for (const cleanup of cleanups.splice(0).reverse()) await cleanup();
});

async function emptyDatabase(): Promise<string> {
  const { url, drop } = await createThrowawayDatabase();
  cleanups.push(drop);
  return url;
}

function connect(url: string): Database {
  const db = createDatabase(url);
  cleanups.push(() => closeDatabase(db));
  return db;
}

describe('runMigrations', () => {
  // Several API instances starting at once all migrate the same database.
  it.each([1, 2, 3])(
    'lets concurrent runs on an empty database all succeed (round %i)',
    async () => {
      const url = await emptyDatabase();
      const first = connect(url);
      const instances = [first, connect(url), connect(url)];

      await Promise.all(instances.map((db) => runMigrations(db)));

      const { rows } = await first.execute<{ total: number }>(
        sql`select count(*)::int as total from drizzle.__drizzle_migrations`,
      );
      expect(rows[0]?.total).toBe(journal.entries.length);
    },
  );

  it('releases the lock when a run fails, so the next run can proceed', async () => {
    const url = await emptyDatabase();
    const db = connect(url);
    // A table the first migration creates already exists, so that migration fails.
    await db.execute(sql`create schema core`);
    await db.execute(sql`create table core.organisation (id int)`);
    await expect(runMigrations(db)).rejects.toThrow();

    await db.execute(sql`drop schema core cascade`);
    await expect(runMigrations(db)).resolves.toBeUndefined();
  });

  it('drops the recovery key and the format v2 keys nothing can open any more', async () => {
    const db = connect(await emptyDatabase());
    // The migrations up to 0006: a database from before the recovery key was dropped.
    const before = mkdtempSync(join(tmpdir(), 'bosco-migrations-'));
    cleanups.push(async () => rmSync(before, { recursive: true }));
    cpSync(migrationsFolder, before, { recursive: true });
    const upTo = journal.entries.findIndex((entry) => entry.tag === '0006_master_key_state') + 1;
    writeFileSync(
      join(before, 'meta/_journal.json'),
      JSON.stringify({ ...journal, entries: journal.entries.slice(0, upTo) }),
    );
    await migrate(db, { migrationsFolder: before });
    const owners: string[] = [];
    for (const name of ['v2-owner', 'v3-owner']) {
      const { personId } = await upsertAccountFromOidc(db, {
        subject: `sub-${name}`,
        email: `${name}@example.com`,
        displayName: name,
      });
      if (!personId) throw new Error('sign-in linked no person');
      owners.push(personId);
    }
    for (const [index, version] of [2, 3].entries()) {
      await db.execute(sql`insert into core.manager_key
        (manager_person_id, wrapped_key, recovery_key)
        values (${owners[index]}, ${Buffer.from([version, 1, 2])}, ${Buffer.from([2, 9])})`);
    }

    await runMigrations(db);

    const rows = await db.select().from(managerKey);
    expect(rows.map((row) => [row.managerPersonId, row.wrappedKey[0]])).toEqual([[owners[1], 3]]);
  });
});
