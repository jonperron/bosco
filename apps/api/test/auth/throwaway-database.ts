import { createDatabase, type Database } from '@bosco/db';

import { assertDisposableDatabase } from '../api-target.js';

/**
 * The database of the server under test (DATABASE_URL), which migrated it, emptied for one test
 * file; `drop()` closes `db` and keeps the database: test files run one at a time.
 */
export async function createMigratedDatabase(): Promise<{
  url: string;
  db: Database;
  drop: () => Promise<void>;
}> {
  const baseUrl = process.env['DATABASE_URL'];
  if (baseUrl === undefined || baseUrl === '') {
    throw new Error('DATABASE_URL is required by the integration suite (see .env.example).');
  }
  const db = createDatabase(baseUrl);
  await emptyServerData(db, baseUrl);
  return { url: baseUrl, db, drop: () => db.$client.end() };
}

/**
 * What the previous test file left, emptied, as a fresh database would be. Kept: the
 * migration journals and what the server wrote at startup (master key state, organisation).
 */
async function emptyServerData(db: Database, url: string): Promise<void> {
  assertDisposableDatabase(url);
  const { rows } = await db.$client.query<{ name: string }>(
    `select format('%I.%I', schemaname, tablename) as name from pg_tables
      where (schemaname = 'core' and tablename not in ('master_key_state', 'organisation'))
         or (schemaname like 'module\\_%' and tablename <> '__bosco_migrations')`,
  );
  if (rows.length > 0) await db.$client.query(`TRUNCATE ${rows.map((row) => row.name).join(', ')}`);
}
