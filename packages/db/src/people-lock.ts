import { sql } from 'drizzle-orm';
import type { Database } from './client.js';

/** A Drizzle transaction, the only place a transaction-scoped lock makes sense. */
export type Transaction = Parameters<Parameters<Database['transaction']>[0]>[0];

/** How long a writer waits for the people lock before giving up. */
const PEOPLE_LOCK_TIMEOUT = '5s';

/** The people lock was not granted in time: another writer holds it. Retry later (HTTP 503). */
export class PeopleWritesBusyError extends Error {
  /** Stable code for HTTP error bodies. */
  readonly code: string = 'people_writes_busy';

  constructor() {
    super('Another people write is in progress; try again shortly.');
    this.name = 'PeopleWritesBusyError';
  }
}

/** The Postgres lock_timeout error (55P03), raw or wrapped by Drizzle. */
export function isLockTimeout(error: unknown): boolean {
  const cause: unknown = error instanceof Error ? error.cause : error;
  return cause instanceof Object && 'code' in cause && cause.code === '55P03';
}

/**
 * Every writer of people and manager attachments (CSV import, manual entry, handover, first
 * sign-in) queues here until commit, so none reads a state another is about to change. The wait
 * is bounded; the demo seed does not take this lock (it runs on an install with no accounts).
 */
export async function lockPeopleWrites(tx: Transaction): Promise<void> {
  try {
    await tx.execute(sql`set local lock_timeout = ${sql.raw(`'${PEOPLE_LOCK_TIMEOUT}'`)}`);
    await tx.execute(sql`select pg_advisory_xact_lock(hashtext('bosco.people_import'))`);
  } catch (error) {
    if (isLockTimeout(error)) throw new PeopleWritesBusyError();
    throw error;
  }
  // The bound covers this wait only: later row locks keep the session default.
  await tx.execute(sql`set local lock_timeout = default`);
}
