import { and, asc, eq, isNull, sql } from 'drizzle-orm';
import pg from 'pg';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import {
  createManagedPerson,
  findManagedPerson,
  handOverPerson,
  HandoverRefusedError,
  isManagedBy,
  isTeamOwner,
  LinkedPersonEmailError,
  listManagedPersons,
  ManagerCycleError,
  PersonEmailConflictError,
  updateManagedPerson,
  wasManagerOf,
} from '../src/access.js';
import { PeopleWritesBusyError } from '../src/people-lock.js';
import { upsertAccountFromOidc } from '../src/accounts.js';
import { createDatabase, type Database } from '../src/client.js';
import { runMigrations } from '../src/migrate.js';
import { account, managerAttachment, person, team } from '../src/schema.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

let db: Database;
let url: string;
let drop: () => Promise<void>;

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
  await db.delete(team);
  await db.delete(managerAttachment);
  await db.delete(account);
  await db.delete(person);
});

// Fictitious records on the reserved example.com domain (RFC 2606).
/** A manager: a person linked to an account, as after a sign-in. */
async function manager(name: string): Promise<string> {
  const signedIn = await upsertAccountFromOidc(db, {
    subject: `sub-${name}`,
    email: `${name}@example.com`,
    displayName: name,
  });
  if (!signedIn.personId) throw new Error('sign-in linked no person');
  return signedIn.personId;
}

async function attach(personId: string, managerId: string, endedAt?: Date): Promise<void> {
  const startedAt = new Date('2025-01-01T00:00:00Z');
  await db.insert(managerAttachment).values({ personId, managerId, startedAt, endedAt });
}

async function currentManagerOf(personId: string): Promise<string[]> {
  const rows = await db
    .select({ managerId: managerAttachment.managerId })
    .from(managerAttachment)
    .where(and(eq(managerAttachment.personId, personId), isNull(managerAttachment.endedAt)));
  return rows.map((row) => row.managerId);
}

describe('listManagedPersons and isManagedBy', () => {
  it('shows a manager only the people currently attached to them, not their N+2', async () => {
    const boss = await manager('boss');
    const lead = await manager('lead');
    const report = await createManagedPerson(db, lead, {
      displayName: 'Report',
      email: 'report@example.com',
    });
    const former = await createManagedPerson(db, boss, {
      displayName: 'Former',
      email: 'former@example.com',
    });
    await attach(lead, boss);
    await handOverPerson(db, {
      personId: former.id,
      fromManagerId: boss,
      toManagerEmail: 'lead@example.com',
    });

    const bossSees = await listManagedPersons(db, boss);
    expect(bossSees.map((row) => row.id)).toEqual([lead]);
    const leadSees = await listManagedPersons(db, lead);
    expect(leadSees.map((row) => row.displayName)).toEqual(['Former', 'Report']);

    expect(await isManagedBy(db, report.id, lead)).toBe(true);
    expect(await isManagedBy(db, report.id, boss)).toBe(false);
    expect(await isManagedBy(db, former.id, boss)).toBe(false);
  });
});

describe('createManagedPerson', () => {
  it('creates the person attached to the manager', async () => {
    const lead = await manager('lead');
    const created = await createManagedPerson(db, lead, {
      displayName: 'New',
      email: 'new@example.com',
    });
    expect(await currentManagerOf(created.id)).toEqual([lead]);
  });

  it('refuses an email already held, case-insensitively, and writes nothing', async () => {
    const lead = await manager('lead');
    await createManagedPerson(db, lead, { displayName: 'One', email: 'one@example.com' });
    await expect(
      createManagedPerson(db, lead, { displayName: 'Two', email: 'ONE@example.com' }),
    ).rejects.toBeInstanceOf(PersonEmailConflictError);
    expect(await listManagedPersons(db, lead)).toHaveLength(1);
  });
});

describe('wasManagerOf', () => {
  it('names only managers whose attachment to the person has ended', async () => {
    const from = await manager('from');
    const to = await manager('to');
    const never = await manager('never');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    await handOverPerson(db, {
      personId: moved.id,
      fromManagerId: from,
      toManagerEmail: 'to@example.com',
    });

    expect(await wasManagerOf(db, moved.id, from)).toBe(true);
    expect(await wasManagerOf(db, moved.id, to)).toBe(false);
    expect(await wasManagerOf(db, moved.id, never)).toBe(false);
  });
});

describe('findManagedPerson and updateManagedPerson', () => {
  it('read and update a person only for their current manager', async () => {
    const lead = await manager('lead');
    const other = await manager('other');
    const kept = await createManagedPerson(db, lead, {
      displayName: 'Kept',
      email: 'kept@example.com',
    });

    expect(await findManagedPerson(db, lead, kept.id)).toMatchObject({ displayName: 'Kept' });
    expect(await findManagedPerson(db, other, kept.id)).toBeNull();
    expect(await updateManagedPerson(db, other, kept.id, { displayName: 'Taken' })).toBeNull();
    const updated = await updateManagedPerson(db, lead, kept.id, { email: 'new@example.com' });
    expect(updated).toMatchObject({ displayName: 'Kept', email: 'new@example.com' });
  });

  it('refuses to change the email of a person who signs in, keeping other changes possible', async () => {
    const lead = await manager('lead');
    const report = await manager('report');
    await attach(report, lead);

    await expect(
      updateManagedPerson(db, lead, report, { email: 'squat@example.com' }),
    ).rejects.toBeInstanceOf(LinkedPersonEmailError);
    const renamed = await updateManagedPerson(db, lead, report, {
      displayName: 'Report Renamed',
      email: 'REPORT@example.com',
    });
    expect(renamed).toMatchObject({ displayName: 'Report Renamed', email: 'REPORT@example.com' });
  });

  it('refuses an email held by another person', async () => {
    const lead = await manager('lead');
    const kept = await createManagedPerson(db, lead, {
      displayName: 'Kept',
      email: 'kept@example.com',
    });
    await expect(
      updateManagedPerson(db, lead, kept.id, { email: 'LEAD@example.com' }),
    ).rejects.toBeInstanceOf(PersonEmailConflictError);
  });
});

describe('handOverPerson', () => {
  it('ends the attachment and opens the new one at the same instant, keeping history', async () => {
    const from = await manager('from');
    const to = await manager('to');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    await handOverPerson(db, {
      personId: moved.id,
      fromManagerId: from,
      toManagerEmail: 'to@example.com',
    });

    const history = await db
      .select()
      .from(managerAttachment)
      .where(eq(managerAttachment.personId, moved.id))
      .orderBy(asc(managerAttachment.startedAt));
    expect(history.map((row) => row.managerId)).toEqual([from, to]);
    const [ended, opened] = history;
    expect(ended?.endedAt?.getTime()).toBe(opened?.startedAt.getTime());
    expect(opened?.endedAt).toBeNull();
  });

  it('runs the hook in the transaction, after the writes, with the ids it changed', async () => {
    const from = await manager('from');
    const to = await manager('to');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    const seen: unknown[] = [];
    await handOverPerson(
      db,
      { personId: moved.id, fromManagerId: from, toManagerEmail: 'to@example.com' },
      async (tx, handedOver) => {
        // Same transaction: the new attachment is visible before the commit.
        const [open] = await tx
          .select({ managerId: managerAttachment.managerId })
          .from(managerAttachment)
          .where(and(eq(managerAttachment.personId, moved.id), isNull(managerAttachment.endedAt)));
        seen.push(open?.managerId, handedOver);
      },
    );
    expect(seen).toEqual([to, { personId: moved.id, previousManagerId: from, newManagerId: to }]);
  });

  it('rolls the handover back when the hook fails', async () => {
    const from = await manager('from');
    await manager('to');
    const kept = await createManagedPerson(db, from, {
      displayName: 'Kept',
      email: 'kept@example.com',
    });
    await expect(
      handOverPerson(
        db,
        { personId: kept.id, fromManagerId: from, toManagerEmail: 'to@example.com' },
        () => Promise.reject(new Error('hook failed')),
      ),
    ).rejects.toThrow('hook failed');
    expect(await isManagedBy(db, kept.id, from)).toBe(true);
  });

  it('refuses a claim by the new manager: only the current manager hands over', async () => {
    const from = await manager('from');
    const to = await manager('to');
    const kept = await createManagedPerson(db, from, {
      displayName: 'Kept',
      email: 'kept@example.com',
    });
    const error: unknown = await handOverPerson(db, {
      personId: kept.id,
      fromManagerId: to,
      toManagerEmail: 'to@example.com',
    }).catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(HandoverRefusedError);
    await manager('other');
    await expect(
      handOverPerson(db, {
        personId: kept.id,
        fromManagerId: to,
        toManagerEmail: 'other@example.com',
      }),
    ).rejects.toMatchObject({ reason: 'not_current_manager' });
    expect(await currentManagerOf(kept.id)).toEqual([from]);
  });

  it('names the new manager by account email, in any letter case', async () => {
    const from = await manager('from');
    const to = await manager('to');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    await handOverPerson(db, {
      personId: moved.id,
      fromManagerId: from,
      toManagerEmail: 'To@Example.COM',
    });
    expect(await currentManagerOf(moved.id)).toEqual([to]);
  });

  it('refuses an email with no manager account: a plain person or no one', async () => {
    const from = await manager('from');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    await db.insert(person).values({ displayName: 'Plain', email: 'plain@example.com' });
    for (const toManagerEmail of ['plain@example.com', 'nobody@example.com']) {
      await expect(
        handOverPerson(db, { personId: moved.id, fromManagerId: from, toManagerEmail }),
      ).rejects.toMatchObject({ reason: 'new_manager_not_eligible' });
    }
    expect(await currentManagerOf(moved.id)).toEqual([from]);
    // A caller who is not the manager learns nothing about which emails have accounts.
    const outsider = await manager('outsider');
    await expect(
      handOverPerson(db, {
        personId: moved.id,
        fromManagerId: outsider,
        toManagerEmail: 'plain@example.com',
      }),
    ).rejects.toMatchObject({ reason: 'not_current_manager' });
  });

  it('refuses the caller themself and the person handed over, writing nothing', async () => {
    const from = await manager('from');
    const lead = await manager('lead');
    await attach(lead, from);
    for (const toManagerEmail of ['FROM@example.com', 'lead@example.com']) {
      await expect(
        handOverPerson(db, { personId: lead, fromManagerId: from, toManagerEmail }),
      ).rejects.toMatchObject({ reason: 'new_manager_not_eligible' });
    }
    const rows = await db
      .select()
      .from(managerAttachment)
      .where(eq(managerAttachment.personId, lead));
    expect(rows).toHaveLength(1);
    expect(rows[0]?.endedAt).toBeNull();
  });

  it('refuses a handover that closes a cycle at any depth', async () => {
    // top manages a, a manages b, b manages c; handing a over to c would close a -> c -> b -> a.
    const top = await manager('top');
    const a = await manager('a');
    const b = await manager('b');
    const c = await manager('c');
    await attach(a, top);
    await attach(b, a);
    await attach(c, b);
    await expect(
      handOverPerson(db, { personId: a, fromManagerId: top, toManagerEmail: 'c@example.com' }),
    ).rejects.toBeInstanceOf(ManagerCycleError);
    expect(await currentManagerOf(a)).toEqual([top]);
  });

  it('lets only one of two concurrent handovers of the same person succeed', async () => {
    const from = await manager('from');
    await manager('one');
    await manager('two');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    const results = await Promise.allSettled([
      handOverPerson(db, {
        personId: moved.id,
        fromManagerId: from,
        toManagerEmail: 'one@example.com',
      }),
      handOverPerson(db, {
        personId: moved.id,
        fromManagerId: from,
        toManagerEmail: 'two@example.com',
      }),
    ]);
    expect(results.filter((result) => result.status === 'fulfilled')).toHaveLength(1);
    const [rejected] = results.filter((result) => result.status === 'rejected');
    expect(rejected?.reason).toBeInstanceOf(HandoverRefusedError);
    expect(await currentManagerOf(moved.id)).toHaveLength(1);
  });

  it('lets only one of two concurrent handovers that together form a cycle succeed', async () => {
    const top = await manager('top');
    const a = await manager('a');
    const b = await manager('b');
    await attach(a, top);
    await attach(b, top);

    // Hold the trigger's lock so both handovers reach it, each with its update done.
    const holder = new pg.Client({ connectionString: url });
    await holder.connect();
    try {
      await holder.query('begin');
      await holder.query(
        "select pg_advisory_xact_lock(hashtext('bosco.manager_attachment_cycle'))",
      );
      const both = Promise.allSettled([
        handOverPerson(db, { personId: a, fromManagerId: top, toManagerEmail: 'b@example.com' }),
        handOverPerson(db, { personId: b, fromManagerId: top, toManagerEmail: 'a@example.com' }),
      ]);
      await waitForAdvisoryWaiters(holder, 2);
      await holder.query('commit');
      const results = await both;
      expect(results.filter((result) => result.status === 'fulfilled')).toHaveLength(1);
      const [rejected] = results.filter((result) => result.status === 'rejected');
      expect(rejected?.reason).toBeInstanceOf(ManagerCycleError);
    } finally {
      await holder.end();
    }
  });
});

async function waitForAdvisoryWaiters(client: pg.Client, expected: number): Promise<void> {
  for (let attempt = 0; attempt < 200; attempt += 1) {
    const { rows } = await client.query<{ waiting: number }>(
      // pg_locks is cluster-wide: count only this database's waiters, not another test file's.
      "select count(*)::int as waiting from pg_locks where locktype = 'advisory' and not granted" +
        ' and database = (select oid from pg_database where datname = current_database())',
    );
    if ((rows[0]?.waiting ?? 0) >= expected) return;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  throw new Error(`fewer than ${expected} writers waited on the cycle lock`);
}

describe('people write lock', () => {
  /** Holds the people-write lock in an open transaction until `release` is called. */
  async function holdLock(): Promise<{ release: () => Promise<void> }> {
    const client = new pg.Client({ connectionString: url });
    await client.connect();
    await client.query('BEGIN');
    await client.query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))");
    return {
      release: async () => {
        await client.query('COMMIT');
        await client.end();
      },
    };
  }

  async function settlesWhileLocked(start: () => Promise<unknown>): Promise<boolean> {
    const lock = await holdLock();
    let settled = false;
    let early = false;
    let run: Promise<unknown> = Promise.resolve();
    try {
      run = start().finally(() => {
        settled = true;
      });
      await new Promise((resolve) => setTimeout(resolve, 300));
      early = settled;
    } finally {
      await lock.release();
    }
    await run;
    return early;
  }

  it('makes createManagedPerson and handOverPerson queue behind a CSV import', async () => {
    const from = await manager('from');
    await manager('to');
    const moved = await createManagedPerson(db, from, {
      displayName: 'Moved',
      email: 'moved@example.com',
    });
    expect(
      await settlesWhileLocked(() =>
        createManagedPerson(db, from, { displayName: 'Other', email: 'other@example.com' }),
      ),
    ).toBe(false);
    expect(
      await settlesWhileLocked(() =>
        handOverPerson(db, {
          personId: moved.id,
          fromManagerId: from,
          toManagerEmail: 'to@example.com',
        }),
      ),
    ).toBe(false);
  });

  it('fails with PeopleWritesBusyError when the lock is not granted within the bound', async () => {
    const boss = await manager('boss');
    const lock = await holdLock();
    try {
      const started = Date.now();
      await expect(
        createManagedPerson(db, boss, {
          displayName: 'Late',
          email: 'late@example.com',
        }),
      ).rejects.toBeInstanceOf(PeopleWritesBusyError);
      expect(Date.now() - started).toBeLessThan(15_000);
    } finally {
      await lock.release();
    }
  });

  it('makes a first sign-in queue behind a CSV import', async () => {
    expect(await settlesWhileLocked(() => manager('late'))).toBe(false);
  });
});

describe('manager_attachment_no_cycle trigger', () => {
  it('refuses any write that closes a cycle, and allows ending or chaining', async () => {
    const a = await manager('a');
    const b = await manager('b');
    const c = await manager('c');
    await attach(b, a);
    await attach(c, b);
    const error: unknown = await attach(a, c).catch((caught: unknown) => caught);
    const cause: unknown = error instanceof Error ? error.cause : undefined;
    expect(cause).toMatchObject({ code: '23514', constraint: 'manager_attachment_no_cycle' });

    // Once c's attachment to b ends, a under c is a plain chain.
    await db
      .update(managerAttachment)
      .set({ endedAt: sql`now()` })
      .where(eq(managerAttachment.personId, c));
    await attach(a, c);
    expect(await currentManagerOf(a)).toEqual([c]);
  });
});

describe('isTeamOwner', () => {
  it('is true only for the manager who owns the team', async () => {
    const owner = await manager('owner');
    const other = await manager('other');
    const [owned] = await db
      .insert(team)
      .values({ name: 'Owned', managerPersonId: owner })
      .returning();
    const [unowned] = await db.insert(team).values({ name: 'Unowned' }).returning();
    expect(await isTeamOwner(db, owned?.id ?? '', owner)).toBe(true);
    expect(await isTeamOwner(db, owned?.id ?? '', other)).toBe(false);
    expect(await isTeamOwner(db, unowned?.id ?? '', owner)).toBe(false);
  });
});
