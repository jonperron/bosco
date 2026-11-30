import { moduleRole, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import pg from 'pg';
import request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { EnvValidationError } from '@/config/env.js';
import { ENABLED_MODULES, startEnabledModules } from '@/modules/modules.module.js';
import { REGISTERED_MODULES, resolveEnabledModules } from '@/modules/registry.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture } from '../rights/rights-fixture.js';

// The career module skeleton: compiled into the image, enabled by BOSCO_MODULES=career, given its
// own schema and role at startup, and refused the core schema by Postgres.

let url: string;
let db: Database;
let drop: () => Promise<void>;
const apps: INestApplication[] = [];

async function startApp(enabledModules: readonly string[]): Promise<INestApplication> {
  // The registry the image ships, as main.ts uses it.
  const app = await createApp({ enabledModules });
  apps.push(app);
  await startEnabledModules(app);
  return app;
}

async function schemaExists(): Promise<boolean> {
  const found = await db.execute(
    sql`select 1 from information_schema.schemata where schema_name = 'module_career'`,
  );
  return found.rows.length === 1;
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
});

afterAll(async () => {
  for (const app of apps) await app.close();
  await drop?.();
});

describe('career module registration', () => {
  it('is registered in the image and named by BOSCO_MODULES=career', () => {
    expect(resolveEnabledModules(REGISTERED_MODULES, ['career']).map((m) => m.name)).toEqual([
      'career',
    ]);
    expect(() => resolveEnabledModules(REGISTERED_MODULES, ['careers'])).toThrow(
      EnvValidationError,
    );
  });
});

describe('career module disabled, then enabled', () => {
  it('mounts nothing and creates nothing while disabled', async () => {
    const app = await startApp([]);
    expect(app.get(ENABLED_MODULES)).toEqual([]);
    const fixture = await buildRightsFixture(db);
    const response = await request(app.getHttpServer())
      .get('/api/modules/career/')
      .set('Cookie', fixture.cookies.current);
    expect(response.status).toBe(404);
    expect(await schemaExists()).toBe(false);
  });

  it('gets its own schema and role once enabled, which Postgres refuses the core schema', async () => {
    const app = await startApp(['career']);
    expect(app.get<{ name: string }[]>(ENABLED_MODULES).map((m) => m.name)).toEqual(['career']);
    expect(await schemaExists()).toBe(true);
    const client = new pg.Client({ connectionString: moduleRole(url, 'career').connectionString });
    await client.connect();
    try {
      const schema = await client.query<{ search_path: string }>('show search_path');
      expect(schema.rows[0]?.search_path).toBe('module_career');
      await expect(client.query('select * from core.person')).rejects.toMatchObject({
        code: '42501',
      });
      await expect(client.query('create table core.intruder (id int)')).rejects.toMatchObject({
        code: '42501',
      });
    } finally {
      await client.end();
    }
  });
});
