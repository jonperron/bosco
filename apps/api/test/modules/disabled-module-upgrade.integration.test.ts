import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { isModuleSetUp, moduleRole, setUpModules, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import type { INestApplication } from '@nestjs/common';
import pg from 'pg';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

// Erasure runs every module's erase hook, enabled or not, against the schema the hook was written
// for. A module enabled once, then disabled before an upgrade, must still get its new migrations.

let url: string;
let db: Database;
let drop: () => Promise<void>;
let scratch: string;
let app: INestApplication | undefined;
const savedUrl = process.env['DATABASE_URL'];

async function careerTables(): Promise<string[]> {
  const client = new pg.Client({ connectionString: moduleRole(url, 'career').connectionString });
  await client.connect();
  try {
    const { rows } = await client.query<{ tablename: string }>(
      `select tablename from pg_tables where schemaname = 'module_career' order by tablename`,
    );
    return rows.map((row) => row.tablename);
  } finally {
    await client.end();
  }
}

beforeAll(async () => {
  ({ url, db, drop } = await createMigratedDatabase());
  process.env['DATABASE_URL'] = url;
  scratch = mkdtempSync(join(tmpdir(), 'disabled-module-'));
});

afterAll(async () => {
  await app?.close();
  rmSync(scratch, { recursive: true, force: true });
  await drop();
  if (savedUrl === undefined) delete process.env['DATABASE_URL'];
  else process.env['DATABASE_URL'] = savedUrl;
});

describe('startup with a disabled module', () => {
  it('applies the new migrations of a module set up once, now disabled, and only those', async () => {
    const folder = careerModule.migrationsFolder;
    if (folder === undefined) throw new Error('the career module has no migrations folder');
    cpSync(folder, scratch, { recursive: true });
    const journalPath = join(scratch, 'meta', '_journal.json');
    const journal = JSON.parse(readFileSync(journalPath, 'utf8')) as {
      entries: { tag: string }[];
    };
    writeFileSync(
      journalPath,
      JSON.stringify({
        ...journal,
        entries: journal.entries.filter((entry) => entry.tag === '0001_career_paths'),
      }),
    );
    await setUpModules(db, url, [{ name: 'career', migrationsFolder: scratch }]);
    expect(await careerTables()).not.toContain('one_on_one');

    const neverSetUp = { ...careerModule, name: 'never-set-up' };
    app = await createApp({ registeredModules: [careerModule, neverSetUp], enabledModules: [] });
    await startEnabledModules(app);

    expect(await careerTables()).toContain('one_on_one');
    expect(await isModuleSetUp(db, moduleRole(url, 'never-set-up'))).toBe(false);
  });
});
