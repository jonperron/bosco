import pg from 'pg';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { assertDisposableDatabase, blackBox } from '../api-target.js';

// The Rust server's job queue (lot R6), seen from its database in URL mode: the daily retention
// purge has one schedule row, due at the next 03:00 UTC. The Nest app keeps pg-boss until R7;
// its schedule is checked in gdpr/retention.integration.test.ts.

describe.skipIf(!blackBox)('Rust job schedule', () => {
  let client: pg.Client;

  beforeAll(async () => {
    client = new pg.Client({
      connectionString: assertDisposableDatabase(process.env['DATABASE_URL']),
    });
    await client.connect();
  });

  afterAll(async () => {
    await client?.end();
  });

  it('schedules the retention purge once a day at 03:00 UTC, in one row', async () => {
    // The runner seeds the row on its first tick, which may come just after health answers.
    let rows: { name: string; next_run: Date }[] = [];
    for (let attempt = 0; attempt < 100 && rows.length === 0; attempt += 1) {
      if (attempt > 0) await new Promise((resolve) => setTimeout(resolve, 100));
      ({ rows } = await client.query<{ name: string; next_run: Date }>(
        'select name, next_run from bosco_jobs.schedule',
      ));
    }
    expect(rows.map((row) => row.name)).toEqual(['retention-purge']);
    const nextRun = rows[0]?.next_run ?? new Date(0);
    expect(nextRun.toISOString()).toMatch(/T03:00:00\.000Z$/);
    const untilNext = nextRun.getTime() - Date.now();
    expect(untilNext).toBeGreaterThan(0);
    expect(untilNext).toBeLessThanOrEqual(24 * 3600 * 1000);
  });
});
