import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { setUpModules, type Database } from '@bosco/db';
import { careerModule } from '@bosco/module-career';
import pg from 'pg';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

// The core skips any module migration whose journal `when` is not after the last one applied, so
// a migration added later with an earlier date is silently lost on installs that already ran the
// older ones. Replay the upgrade: an install holding only the career paths migration.

let url: string;
let db: Database;
let drop: () => Promise<void>;
let scratch: string;

async function tableNames(): Promise<string[]> {
  const client = new pg.Client({ connectionString: url });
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
  scratch = mkdtempSync(join(tmpdir(), 'career-migrations-'));
});

afterAll(async () => {
  rmSync(scratch, { recursive: true, force: true });
  await drop();
});

describe('career module upgrade', () => {
  it('adds the 1:1 and objective tables to an install that ran only 0001', async () => {
    const folder = careerModule.migrationsFolder;
    if (folder === undefined) throw new Error('the career module has no migrations folder');
    // The install as it was before the 1:1s: the migrations up to 0001_career_paths only.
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
    expect(await tableNames()).toContain('career_path');
    expect(await tableNames()).not.toContain('one_on_one');

    await setUpModules(db, url, [{ name: 'career', migrationsFolder: folder }]);
    expect(await tableNames()).toEqual(
      expect.arrayContaining([
        'career_path',
        'one_on_one',
        'objective',
        'objective_key_result',
        'objective_one_on_one',
        'training_item',
        'team_budget',
      ]),
    );
  });

  /** An install that ran the career migrations up to, and without, `missing`. */
  async function upgradeFrom(missing: string, absent: string, added: string[]) {
    const folder = careerModule.migrationsFolder;
    if (folder === undefined) throw new Error('the career module has no migrations folder');
    const second = await createMigratedDatabase();
    const previousUrl = url;
    const before = mkdtempSync(join(tmpdir(), 'career-migrations-'));
    url = second.url;
    try {
      cpSync(folder, before, { recursive: true });
      const journalPath = join(before, 'meta', '_journal.json');
      const journal = JSON.parse(readFileSync(journalPath, 'utf8')) as {
        entries: { tag: string }[];
      };
      const cut = journal.entries.findIndex((entry) => entry.tag === missing);
      writeFileSync(
        journalPath,
        JSON.stringify({ ...journal, entries: journal.entries.slice(0, cut) }),
      );

      await setUpModules(second.db, url, [{ name: 'career', migrationsFolder: before }]);
      expect(await tableNames()).toContain('one_on_one');
      expect(await tableNames()).not.toContain(absent);

      await setUpModules(second.db, url, [{ name: 'career', migrationsFolder: folder }]);
      expect(await tableNames()).toEqual(expect.arrayContaining(added));
    } finally {
      rmSync(before, { recursive: true, force: true });
      url = previousUrl;
      await second.drop();
    }
  }

  it('adds the objectives tables to an install that already ran the 1:1s migration', async () => {
    await upgradeFrom('0004_objectives', 'objective', ['objective', 'training_item']);
  });

  it('adds the training plan tables to an install that already ran the objectives', async () => {
    await upgradeFrom('0005_training_plan', 'training_item', [
      'career_placement',
      'assessment',
      'skill_to_grow',
      'training_item',
      'team_budget',
    ]);
  });
});
