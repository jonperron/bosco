import { randomUUID } from 'node:crypto';
import pg from 'pg';
import type { Database } from '../src/client.js';

const baseUrl = process.env.DATABASE_URL;
if (!baseUrl) {
  throw new Error('DATABASE_URL is required by the integration suite (see .env.example).');
}

/** Creates an empty database for one test file; `drop()` removes it at the end. */
export async function createThrowawayDatabase(): Promise<{
  url: string;
  drop: () => Promise<void>;
}> {
  const name = `bosco_test_${randomUUID().replaceAll('-', '')}`;
  const admin = new pg.Client({ connectionString: baseUrl });
  await admin.connect();
  await admin.query(`CREATE DATABASE "${name}"`);
  const url = new URL(baseUrl ?? '');
  url.pathname = `/${name}`;
  return {
    url: url.toString(),
    drop: async () => {
      try {
        // No FORCE: Postgres waits up to 5 s for connections still closing (runMigrations does
        // not wait for its destroyed one) instead of killing them with an unhandled 57P01, and a
        // leaked connection fails the drop loudly.
        await admin.query(`DROP DATABASE IF EXISTS "${name}"`);
      } finally {
        await admin.end();
      }
    },
  };
}

/** Ends the pool and waits until every socket it still holds is closed. */
export async function closeDatabase(db: Database): Promise<void> {
  const pool = db.$client;
  let open = pool.totalCount;
  const closed = new Promise<void>((resolve) => {
    if (open === 0) resolve();
    pool.on('remove', () => --open === 0 && resolve());
  });
  await pool.end();
  await closed;
}
