import { createHash } from 'node:crypto';
import { count, eq, sql } from 'drizzle-orm';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';
import {
  AccountEmailConflictError,
  AccountPersonLinkedError,
  upsertAccountFromOidc,
  type OidcIdentity,
} from '../src/accounts.js';
import { createDatabase, type Database } from '../src/client.js';
import { runMigrations } from '../src/migrate.js';
import { account, managerAttachment, person, session } from '../src/schema.js';
import {
  createSession,
  deleteAccountSessions,
  deleteExpiredSessions,
  deleteSession,
  findSession,
} from '../src/sessions.js';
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
  await db.delete(managerAttachment);
  await db.delete(account);
  await db.delete(person);
});

// Fictitious identities on the reserved example.com domain (RFC 2606).
const ada: OidcIdentity = {
  subject: 'sub-ada',
  email: 'ada@example.com',
  displayName: 'Ada Alpha',
};
const bo: OidcIdentity = { subject: 'sub-bo', email: 'bo@example.com', displayName: 'Bo Beta' };

/** Moves a session into the past: created two hours ago, expired one hour ago. */
async function expire(token: string): Promise<void> {
  const hash = createHash('sha256').update(token).digest('hex');
  await db
    .update(session)
    .set({
      createdAt: sql`now() - interval '2 hours'`,
      expiresAt: sql`now() - interval '1 hour'`,
    })
    .where(eq(session.tokenHash, hash));
}

async function sessionCount(): Promise<number> {
  const [row] = await db.select({ total: count() }).from(session);
  return row?.total ?? 0;
}

describe('upsertAccountFromOidc', () => {
  it('creates the account at first login', async () => {
    const created = await upsertAccountFromOidc(db, ada);
    expect(created).toMatchObject({
      oidcSubject: 'sub-ada',
      email: 'ada@example.com',
      displayName: 'Ada Alpha',
    });
    const [row] = await db.select({ total: count() }).from(account);
    expect(row?.total).toBe(1);
  });

  it('matches on the subject and follows an email and name change', async () => {
    const first = await upsertAccountFromOidc(db, ada);
    const renamed = await upsertAccountFromOidc(db, {
      subject: 'sub-ada',
      email: 'ada.alpha@example.com',
      displayName: 'Ada A.',
    });
    expect(renamed.id).toBe(first.id);
    expect(renamed).toMatchObject({ email: 'ada.alpha@example.com', displayName: 'Ada A.' });
  });

  it('refuses an email held by another subject, ignoring case, and changes nothing', async () => {
    const held = await upsertAccountFromOidc(db, ada);
    const intruder = { subject: 'sub-other', email: 'ADA@example.com', displayName: 'Other' };
    const error: unknown = await upsertAccountFromOidc(db, intruder).then(
      () => undefined,
      (reason: unknown) => reason,
    );
    expect(error).toBeInstanceOf(AccountEmailConflictError);
    // The driver error's detail quotes the email: it must not travel with the error.
    expect(error).not.toHaveProperty('cause');
    const rows = await db.select().from(account);
    expect(rows).toEqual([held]);
  });

  it('refuses an email change onto another account', async () => {
    await upsertAccountFromOidc(db, ada);
    await upsertAccountFromOidc(db, bo);
    await expect(
      upsertAccountFromOidc(db, { ...bo, email: 'ada@example.com' }),
    ).rejects.toBeInstanceOf(AccountEmailConflictError);
  });

  it('passes on database errors other than an email conflict', async () => {
    // Postgres text cannot hold NUL: the insert fails, but not on the email index.
    const error: unknown = await upsertAccountFromOidc(db, { ...ada, displayName: 'A\u0000' }).then(
      () => undefined,
      (reason: unknown) => reason,
    );
    expect(error).toBeInstanceOf(Error);
    expect(error).not.toBeInstanceOf(AccountEmailConflictError);
  });

  it('creates one account when the same first login arrives twice at once', async () => {
    const [one, two] = await Promise.all([
      upsertAccountFromOidc(db, ada),
      upsertAccountFromOidc(db, ada),
    ]);
    expect(one.id).toBe(two.id);
  });
});

describe('account to person link', () => {
  async function personsWithEmail(email: string) {
    return db
      .select()
      .from(person)
      .where(sql`lower(${person.email}) = lower(${email})`);
  }

  it('creates the person at first sign-in and links the account to it', async () => {
    const created = await upsertAccountFromOidc(db, ada);
    const persons = await personsWithEmail(ada.email);
    expect(persons).toHaveLength(1);
    expect(persons[0]?.displayName).toBe('Ada Alpha');
    expect(created.personId).toBe(persons[0]?.id);
  });

  it('links to the person whose email matches regardless of case, creating none', async () => {
    const [kept] = await db
      .insert(person)
      .values({ displayName: 'Ada (kept by a manager)', email: 'ADA@Example.com' })
      .returning();
    const created = await upsertAccountFromOidc(db, ada);
    expect(created.personId).toBe(kept?.id);
    expect(await personsWithEmail(ada.email)).toHaveLength(1);
  });

  it('does not link a person who already has a current manager', async () => {
    const [boss, colleague] = await db
      .insert(person)
      .values([
        { displayName: 'Boss', email: 'boss@example.com' },
        { displayName: 'Ada (kept by a manager)', email: ada.email },
      ])
      .returning();
    await db
      .insert(managerAttachment)
      .values({ personId: colleague?.id ?? '', managerId: boss?.id ?? '' });
    const signedIn = await upsertAccountFromOidc(db, ada);
    // No person of its own either: the email is taken, so the account has no access.
    expect(signedIn.personId).toBeNull();
    expect(await personsWithEmail(ada.email)).toHaveLength(1);
    // Signing in again changes nothing, until the attachment ends.
    expect(
      (await upsertAccountFromOidc(db, { ...ada, email: 'ADA@Example.com' })).personId,
    ).toBeNull();
    await db.update(managerAttachment).set({ endedAt: new Date() });
    expect((await upsertAccountFromOidc(db, ada)).personId).toBe(colleague?.id);
  });

  it('links a person whose only attachment has ended', async () => {
    const [boss, former] = await db
      .insert(person)
      .values([
        { displayName: 'Boss', email: 'boss@example.com' },
        { displayName: 'Ada (former report)', email: ada.email },
      ])
      .returning();
    await db.insert(managerAttachment).values({
      personId: former?.id ?? '',
      managerId: boss?.id ?? '',
      startedAt: new Date('2024-01-01T00:00:00Z'),
      endedAt: new Date('2025-01-01T00:00:00Z'),
    });
    expect((await upsertAccountFromOidc(db, ada)).personId).toBe(former?.id);
  });

  it('links an account created before the link existed at its next sign-in', async () => {
    await db
      .insert(account)
      .values({ oidcSubject: ada.subject, email: ada.email, displayName: 'A' });
    const signedIn = await upsertAccountFromOidc(db, ada);
    expect(signedIn.personId).not.toBeNull();
  });

  it('keeps the link when the account email changes', async () => {
    const first = await upsertAccountFromOidc(db, ada);
    const renamed = await upsertAccountFromOidc(db, { ...ada, email: 'ada.new@example.com' });
    expect(renamed.personId).toBe(first.personId);
  });

  it('refuses a sign-in whose person is already linked to another account', async () => {
    await upsertAccountFromOidc(db, ada);
    await upsertAccountFromOidc(db, { ...ada, email: 'ada.new@example.com' });
    await expect(
      upsertAccountFromOidc(db, { ...bo, email: 'ada@example.com' }),
    ).rejects.toBeInstanceOf(AccountPersonLinkedError);
    const [row] = await db.select({ total: count() }).from(account);
    expect(row?.total).toBe(1);
  });
});

describe('sessions', () => {
  it('returns a random token once and stores only its SHA-256 hash', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const first = await createSession(db, id, 3600);
    const second = await createSession(db, id, 3600);
    expect(first.token).toMatch(/^[\w-]{43}$/);
    expect(second.token).not.toBe(first.token);

    const rows = await db.select().from(session).where(eq(session.accountId, id));
    const hashes = rows.map((row) => row.tokenHash).sort();
    const expected = [first.token, second.token]
      .map((token) => createHash('sha256').update(token).digest('hex'))
      .sort();
    expect(hashes).toEqual(expected);
  });

  it('finds a valid session with its account, and expires it after its lifetime', async () => {
    const created = await upsertAccountFromOidc(db, ada);
    const { token, expiresAt } = await createSession(db, created.id, 3600);
    const lifetime = expiresAt.getTime() - Date.now();
    // Database and test clocks may differ by a few seconds.
    expect(Math.abs(lifetime - 3600_000)).toBeLessThan(10_000);

    await expect(findSession(db, token)).resolves.toEqual({ account: created, expiresAt });
    await expect(findSession(db, 'not-a-token')).resolves.toBeNull();

    await expire(token);
    await expect(findSession(db, token)).resolves.toBeNull();
  });

  it('refuses a session older than the maximum age, whatever its stored expiry', async () => {
    const created = await upsertAccountFromOidc(db, ada);
    // A session from before a shorter lifetime: created 2 hours ago, expiring in 5 days.
    const { token } = await createSession(db, created.id, 3600);
    const hash = createHash('sha256').update(token).digest('hex');
    await db
      .update(session)
      .set({
        createdAt: sql`now() - interval '2 hours'`,
        expiresAt: sql`now() + interval '5 days'`,
      })
      .where(eq(session.tokenHash, hash));

    await expect(findSession(db, token, 3600)).resolves.toBeNull();
    await expect(findSession(db, token, 3 * 3600)).resolves.not.toBeNull();
    // Without a maximum age, only the stored expiry counts.
    await expect(findSession(db, token)).resolves.not.toBeNull();
  });

  it.each([0, -1, 0.5, 2 ** 31, Number.NaN, Number.POSITIVE_INFINITY])(
    'refuses a lifetime of %s seconds',
    async (lifetime) => {
      const { id } = await upsertAccountFromOidc(db, ada);
      await expect(createSession(db, id, lifetime)).rejects.toBeInstanceOf(RangeError);
      expect(await sessionCount()).toBe(0);
    },
  );

  it('enforces a positive lifetime in the database too', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const tokenHash = createHash('sha256').update('t').digest('hex');
    const write = db.insert(session).values({ tokenHash, accountId: id, expiresAt: new Date(0) });
    await expect(write).rejects.toMatchObject({
      cause: { constraint: 'session_expires_after_created' },
    });
  });

  it('refuses to store anything but a SHA-256 hex digest as the token hash', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const expiresAt = new Date(Date.now() + 3600_000);
    const write = db.insert(session).values({ tokenHash: 'raw-token', accountId: id, expiresAt });
    await expect(write).rejects.toMatchObject({
      cause: { constraint: 'session_token_hash_format' },
    });
  });

  it('deletes a session at logout', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const kept = await createSession(db, id, 3600);
    const { token } = await createSession(db, id, 3600);

    await expect(deleteSession(db, token)).resolves.toBe(true);
    await expect(findSession(db, token)).resolves.toBeNull();
    await expect(deleteSession(db, token)).resolves.toBe(false);
    await expect(findSession(db, kept.token)).resolves.not.toBeNull();
  });

  it('deletes every session of one account, and only that account', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const other = await upsertAccountFromOidc(db, bo);
    const laptop = await createSession(db, id, 3600);
    const phone = await createSession(db, id, 3600);
    const kept = await createSession(db, other.id, 3600);

    await expect(deleteAccountSessions(db, id)).resolves.toBe(2);
    await expect(findSession(db, laptop.token)).resolves.toBeNull();
    await expect(findSession(db, phone.token)).resolves.toBeNull();
    await expect(findSession(db, kept.token)).resolves.not.toBeNull();
    await expect(deleteAccountSessions(db, id)).resolves.toBe(0);
  });

  it('deletes only expired sessions', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const live = await createSession(db, id, 3600);
    const old = await createSession(db, id, 3600);
    await expire(old.token);

    await expect(deleteExpiredSessions(db)).resolves.toBe(1);
    expect(await sessionCount()).toBe(1);
    await expect(findSession(db, live.token)).resolves.not.toBeNull();
  });

  it('with a maximum age, also deletes the sessions older than it', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    const live = await createSession(db, id, 3600);
    const old = await createSession(db, id, 3600);
    const hash = createHash('sha256').update(old.token).digest('hex');
    await db
      .update(session)
      .set({
        createdAt: sql`now() - interval '2 hours'`,
        expiresAt: sql`now() + interval '5 days'`,
      })
      .where(eq(session.tokenHash, hash));

    await expect(deleteExpiredSessions(db)).resolves.toBe(0);
    await expect(deleteExpiredSessions(db, 3600)).resolves.toBe(1);
    expect(await sessionCount()).toBe(1);
    await expect(findSession(db, live.token)).resolves.not.toBeNull();
  });

  it('dies with its account', async () => {
    const { id } = await upsertAccountFromOidc(db, ada);
    await createSession(db, id, 3600);
    await db.delete(account).where(eq(account.id, id));
    expect(await sessionCount()).toBe(0);
  });
});
