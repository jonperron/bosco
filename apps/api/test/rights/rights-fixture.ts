import {
  account,
  createManagedPerson,
  createSession,
  handOverPerson,
  managerAttachment,
  managerKey,
  person,
  session,
  team,
  teamMembership,
  upsertAccountFromOidc,
  type Database,
} from '@bosco/db';

// Fictitious records on the reserved example.test domain (RFC 2606).

/** Who acts, seen from the target person. */
export type Actor = 'current' | 'previous' | 'other' | 'nPlus2' | 'unlinked';

export interface RightsFixture {
  /** The person every row targets: managed by `current`, handed over from `previous`. */
  readonly targetId: string;
  /** Person id of each actor; null for the account linked to no person. */
  readonly personIds: Readonly<Record<Actor, string | null>>;
  /** Session cookie of each actor. */
  readonly cookies: Readonly<Record<Actor, string>>;
}

async function signedIn(
  db: Database,
  name: string,
): Promise<{ accountId: string; personId: string }> {
  const row = await upsertAccountFromOidc(db, {
    subject: `sub-${name}`,
    email: `${name}@example.test`,
    displayName: name,
  });
  if (row.personId === null) throw new Error('sign-in linked no person');
  return { accountId: row.id, personId: row.personId };
}

async function cookieFor(db: Database, accountId: string): Promise<string> {
  const { token } = await createSession(db, accountId, 3600);
  return `__Host-bosco_session=${token}`;
}

/** Empties the core tables the rights tests write to. */
export async function clearCore(db: Database): Promise<void> {
  await db.delete(session);
  await db.delete(managerKey);
  await db.delete(teamMembership);
  await db.delete(team);
  await db.delete(managerAttachment);
  await db.delete(account);
  await db.delete(person);
}

/**
 * previous hands the target over to current; nPlus2 manages current; other manages no one;
 * unlinked is an account with no person (created before the link existed).
 */
export async function buildRightsFixture(db: Database): Promise<RightsFixture> {
  await clearCore(db);
  const previous = await signedIn(db, 'previous');
  const current = await signedIn(db, 'current');
  const other = await signedIn(db, 'other');
  const nPlus2 = await signedIn(db, 'nplus2');
  await db
    .insert(managerAttachment)
    .values({ personId: current.personId, managerId: nPlus2.personId });
  const target = await createManagedPerson(db, previous.personId, {
    displayName: 'Target',
    email: 'target@example.test',
  });
  await handOverPerson(db, {
    personId: target.id,
    fromManagerId: previous.personId,
    toManagerEmail: 'current@example.test',
  });
  const [unlinked] = await db
    .insert(account)
    .values({ oidcSubject: 'sub-unlinked', email: 'unlinked@example.test', displayName: 'U' })
    .returning();
  if (!unlinked) throw new Error('account insert returned no row');
  const linked = { current, previous, other, nPlus2 };
  const cookies = {
    current: await cookieFor(db, current.accountId),
    previous: await cookieFor(db, previous.accountId),
    other: await cookieFor(db, other.accountId),
    nPlus2: await cookieFor(db, nPlus2.accountId),
    unlinked: await cookieFor(db, unlinked.id),
  };
  return {
    targetId: target.id,
    personIds: {
      current: linked.current.personId,
      previous: linked.previous.personId,
      other: linked.other.personId,
      nPlus2: linked.nPlus2.personId,
      unlinked: null,
    },
    cookies,
  };
}
