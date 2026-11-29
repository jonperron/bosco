import { sql } from 'drizzle-orm';

/** A transaction handle or the database: anything that can run a statement. */
interface Executor {
  execute(query: ReturnType<typeof sql>): PromiseLike<unknown>;
}

/**
 * Every writer of people and manager attachments (CSV import, manual entry, handover, first
 * sign-in) queues here until commit, so none reads a state another is about to change.
 */
export async function lockPeopleWrites(tx: Executor): Promise<void> {
  await tx.execute(sql`select pg_advisory_xact_lock(hashtext('bosco.people_import'))`);
}
