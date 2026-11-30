import { eq, sql } from 'drizzle-orm';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import { appendAuditEntry } from '../src/audit-log.js';
import { createDatabase, type Database } from '../src/client.js';
import { runMigrations } from '../src/migrate.js';
import { auditLog, person } from '../src/schema.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

let db: Database;
let drop: () => Promise<void>;

beforeAll(async () => {
  const created = await createThrowawayDatabase();
  drop = created.drop;
  db = createDatabase(created.url);
  await runMigrations(db);
});

afterAll(async () => {
  if (db) await closeDatabase(db);
  await drop?.();
});

beforeEach(async () => {
  await db.delete(auditLog);
  await db.delete(person);
});

async function newPerson(name: string): Promise<string> {
  const [row] = await db
    .insert(person)
    .values({ displayName: name, email: `${name.toLowerCase()}@example.com` })
    .returning({ id: person.id });
  if (row === undefined) throw new Error('no person inserted');
  return row.id;
}

describe('core.audit_log', () => {
  it('appends an entry, timestamped by the database', async () => {
    const actor = await newPerson('Actor');
    await appendAuditEntry(db, {
      actorPersonId: actor,
      action: 'decrypt',
      module: 'notes',
      purpose: 'note:1',
    });
    const rows = await db.select().from(auditLog);
    expect(rows).toEqual([
      {
        id: expect.any(String),
        occurredAt: expect.any(Date),
        actorPersonId: actor,
        action: 'decrypt',
        subjectPersonId: null,
        module: 'notes',
        purpose: 'note:1',
      },
    ]);
  });

  it('refuses an action outside the closed set', async () => {
    const actor = await newPerson('Actor');
    await expect(
      db.execute(
        sql`insert into core.audit_log (actor_person_id, action) values (${actor}, 'peek')`,
      ),
    ).rejects.toMatchObject({ cause: { code: '23514' } });
  });

  it('records a system action with no actor', async () => {
    await appendAuditEntry(db, { actorPersonId: null, action: 'decrypt' });
    expect(await db.select().from(auditLog)).toMatchObject([{ actorPersonId: null }]);
  });

  it('keeps the rows of a person once that person is deleted (no foreign key)', async () => {
    const actor = await newPerson('Actor');
    const subject = await newPerson('Subject');
    await appendAuditEntry(db, {
      actorPersonId: actor,
      action: 'decrypt',
      subjectPersonId: subject,
    });
    await db.delete(person).where(eq(person.id, subject));
    await db.delete(person).where(eq(person.id, actor));
    const rows = await db.select().from(auditLog);
    expect(rows).toMatchObject([{ actorPersonId: actor, subjectPersonId: subject }]);
  });
});
