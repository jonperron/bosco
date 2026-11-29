import { randomUUID } from 'node:crypto';

import { createDatabase, moduleRole, runMigrations, type Database } from '@bosco/db';
import pg from 'pg';

/** A migrated, empty database for one test file; `drop()` closes `db` and removes it. */
export async function createMigratedDatabase(): Promise<{
  url: string;
  db: Database;
  drop: () => Promise<void>;
}> {
  const baseUrl = process.env['DATABASE_URL'];
  if (baseUrl === undefined || baseUrl === '') {
    throw new Error('DATABASE_URL is required by the integration suite (see .env.example).');
  }
  const name = `bosco_test_${randomUUID().replaceAll('-', '')}`;
  const admin = new pg.Client({ connectionString: baseUrl });
  await admin.connect();
  await admin.query(`CREATE DATABASE "${name}"`);
  const url = new URL(baseUrl);
  url.pathname = `/${name}`;
  const db = createDatabase(url.toString());
  await runMigrations(db);
  return {
    url: url.toString(),
    db,
    drop: async () => {
      await db.$client.end();
      // No FORCE: pool.end() (here and in app.close()) resolves before the sockets close, and a
      // forced drop kills those closing backends (unhandled 57P01). A plain drop waits for them
      // (up to 5 s), and fails loudly if a connection really leaked.
      try {
        await admin.query(`DROP DATABASE IF EXISTS "${name}"`);
        // Module roles are cluster-wide and carry a tag of this database's name: drop them too.
        const prefix = moduleRole(url.toString(), 'x').role.slice(0, -1);
        const { rows } = await admin.query<{ rolname: string }>(
          'select rolname from pg_roles where starts_with(rolname, $1)',
          [prefix],
        );
        for (const { rolname } of rows) await admin.query(`DROP ROLE "${rolname}"`);
      } finally {
        await admin.end();
      }
    },
  };
}
