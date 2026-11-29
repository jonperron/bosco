import pg from 'pg';
import { expect, it } from 'vitest';
import { createThrowawayDatabase } from './throwaway-database.js';

// runMigrations destroys its connection without waiting for the socket to close; a drop that
// terminated it made its client raise an unhandled 57P01 (flaky CI on the migrate suite).
it('lets a connection still open on the database finish instead of terminating it', async () => {
  const { url, drop } = await createThrowawayDatabase();
  const client = new pg.Client({ connectionString: url });
  const clientErrors: unknown[] = [];
  client.on('error', (error) => clientErrors.push(error));
  await client.connect();
  // Settles to true or to the query's error, and ends the client even when drop() throws.
  const finished = client
    .query('select pg_sleep(0.5)')
    .then(
      () => true,
      (error: unknown) => error,
    )
    .finally(() => client.end());

  await drop();

  expect(await finished).toBe(true);
  expect(clientErrors).toEqual([]);
});
