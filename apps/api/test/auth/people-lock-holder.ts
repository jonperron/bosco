import pg from 'pg';

/**
 * Holds the people-writes lock of @bosco/db from another connection, as a long CSV import would,
 * so the next writer gives up after the lock wait bound (5 s). Returns the release function.
 */
export async function holdPeopleLock(url: string): Promise<() => Promise<void>> {
  const holder = new pg.Client({ connectionString: url });
  await holder.connect();
  try {
    await holder.query("select pg_advisory_lock(hashtext('bosco.people_import'))");
  } catch (error) {
    await holder.end();
    throw error;
  }
  return async () => {
    try {
      await holder.query("select pg_advisory_unlock(hashtext('bosco.people_import'))");
    } finally {
      await holder.end();
    }
  };
}
