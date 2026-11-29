import { eq } from 'drizzle-orm';
import pg from 'pg';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import { createManagedPerson, isManagedBy, listManagedPersons } from '../src/access.js';
import { createDatabase, type Database } from '../src/client.js';
import {
  importManagedPeople,
  NotManagedPeopleError,
  PeopleImportTimeoutError,
} from '../src/managed-people-import.js';
import { runMigrations } from '../src/migrate.js';
import { PeopleWritesBusyError } from '../src/people-lock.js';
import { managerAttachment, person } from '../src/schema.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

// Fictitious records on the reserved example.test domain (RFC 2606).

let db: Database;
let url: string;
let drop: () => Promise<void>;
let managerId: string;
let otherId: string;

beforeAll(async () => {
  const created = await createThrowawayDatabase();
  drop = created.drop;
  url = created.url;
  db = createDatabase(url);
  await runMigrations(db);
});

afterAll(async () => {
  if (db) await closeDatabase(db);
  await drop?.();
});

beforeEach(async () => {
  await db.delete(managerAttachment);
  await db.delete(person);
  const rows = await db
    .insert(person)
    .values([
      { displayName: 'Manager', email: 'manager@example.test' },
      { displayName: 'Other', email: 'other@example.test' },
    ])
    .returning();
  managerId = rows[0]?.id ?? '';
  otherId = rows[1]?.id ?? '';
  await createManagedPerson(db, managerId, { displayName: 'Mine', email: 'mine@example.test' });
  await createManagedPerson(db, otherId, { displayName: 'Theirs', email: 'theirs@example.test' });
});

describe('importManagedPeople', () => {
  it('creates people attached to the manager and renames those they manage', async () => {
    await createManagedPerson(db, managerId, { displayName: 'Also', email: 'also@example.test' });
    const result = await importManagedPeople(db, managerId, [
      { displayName: 'Mine Renamed', email: 'MINE@example.test' },
      { displayName: 'New', email: 'new@example.test' },
      { displayName: 'Also Renamed', email: 'also@example.test' },
    ]);

    expect(result).toEqual({ created: 1, updated: 2 });
    const names = (await listManagedPersons(db, managerId)).map((row) => row.displayName);
    expect(names).toEqual(['Also Renamed', 'Mine Renamed', 'New']);
  });

  it('refuses the whole import on people the manager does not manage, by row index', async () => {
    const error = await importManagedPeople(db, managerId, [
      { displayName: 'New', email: 'new@example.test' },
      { displayName: 'Stolen', email: 'theirs@example.test' },
      { displayName: 'Unattached', email: 'other@example.test' },
      { displayName: 'Myself', email: 'manager@example.test' },
    ]).catch((caught: unknown) => caught);

    expect(error).toBeInstanceOf(NotManagedPeopleError);
    expect((error as NotManagedPeopleError).indexes).toEqual([1, 2, 3]);
    expect(await db.select().from(person).where(eq(person.email, 'new@example.test'))).toEqual([]);
    const [theirs] = await db.select().from(person).where(eq(person.email, 'theirs@example.test'));
    expect(theirs?.displayName).toBe('Theirs');
    expect(await isManagedBy(db, theirs?.id ?? '', otherId)).toBe(true);
  });

  it('gives up with a 503-class error when a statement runs past its bound', async () => {
    const holder = new pg.Client({ connectionString: url });
    await holder.connect();
    try {
      // A row lock on the person the import renames, without the people lock.
      await holder.query('begin');
      await holder.query("select 1 from core.person where email = 'mine@example.test' for update");
      const error = await importManagedPeople(db, managerId, [
        { displayName: 'Blocked', email: 'mine@example.test' },
      ]).catch((caught: unknown) => caught);

      expect(error).toBeInstanceOf(PeopleImportTimeoutError);
      expect(error).toBeInstanceOf(PeopleWritesBusyError);
      expect((error as PeopleImportTimeoutError).code).toBe('people_import_timeout');
    } finally {
      await holder.query('rollback');
      await holder.end();
    }
  }, 15_000);
});
