import { randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import pg from 'pg';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { createDatabase, type Database } from '../src/client.js';
import { runMigrations } from '../src/migrate.js';
import { moduleRole, setUpModules } from '../src/modules.js';
import { closeDatabase, createThrowawayDatabase } from './throwaway-database.js';

const migrationsFolder = fileURLToPath(new URL('./fixtures/module-migrations', import.meta.url));
const FIXTURE = { name: 'fixture', migrationsFolder };

let url: string;
let db: Database;
let drop: () => Promise<void>;
const roleNames: string[] = [];

/** Runs one query as the module's own role, through the connection string the core derives. */
async function asModule(name: string, text: string): Promise<pg.QueryResult> {
  const client = new pg.Client({ connectionString: moduleRole(url, name).connectionString });
  await client.connect();
  try {
    return await client.query(text);
  } finally {
    await client.end();
  }
}

async function asAdmin(text: string): Promise<pg.QueryResult> {
  const client = new pg.Client({ connectionString: url });
  await client.connect();
  try {
    return await client.query(text);
  } finally {
    await client.end();
  }
}

beforeAll(async () => {
  ({ url, drop } = await createThrowawayDatabase());
  db = createDatabase(url);
  await runMigrations(db);
  roleNames.push(moduleRole(url, 'fixture').role);
  await setUpModules(db, url, [FIXTURE]);
});

afterAll(async () => {
  await closeDatabase(db);
  await drop();
  // Roles are cluster-wide: they outlive the dropped database.
  const admin = new pg.Client({ connectionString: process.env.DATABASE_URL });
  await admin.connect();
  try {
    for (const role of roleNames) await admin.query(`DROP ROLE IF EXISTS "${role}"`);
  } finally {
    await admin.end();
  }
});

describe('setUpModules', () => {
  it('applies the module migrations in the module schema, owned by the module role', async () => {
    const { rows } = await asAdmin(
      `select tableowner from pg_tables where schemaname = 'module_fixture' and tablename = 'item'`,
    );
    expect(rows).toEqual([{ tableowner: moduleRole(url, 'fixture').role }]);
    await asModule('fixture', `insert into item (label) values ('one')`);
    expect((await asModule('fixture', 'select label from item')).rows).toEqual([{ label: 'one' }]);
  });

  it('refuses the module role any read of the core schema', async () => {
    await expect(asModule('fixture', 'select * from core.person')).rejects.toMatchObject({
      code: '42501',
    });
    await expect(asModule('fixture', 'select * from core.account')).rejects.toMatchObject({
      code: '42501',
    });
    await expect(
      asModule('fixture', 'select * from drizzle.__drizzle_migrations'),
    ).rejects.toMatchObject({ code: '42501' });
  });

  it('gives the module role no way to grow its own rights', async () => {
    await expect(asModule('fixture', 'create schema other')).rejects.toMatchObject({
      code: '42501',
    });
    await expect(asModule('fixture', 'set role bosco')).rejects.toMatchObject({ code: '42501' });
    const { rows } = await asAdmin(
      `select rolsuper, rolcreaterole, rolcreatedb, rolinherit, rolreplication, rolbypassrls
       from pg_roles where rolname = '${moduleRole(url, 'fixture').role}'`,
    );
    expect(rows).toEqual([
      {
        rolsuper: false,
        rolcreaterole: false,
        rolcreatedb: false,
        rolinherit: false,
        rolreplication: false,
        rolbypassrls: false,
      },
    ]);
  });

  it('stores no plain-text password for the role', async () => {
    const { rows } = await asAdmin(
      `select rolpassword like 'SCRAM-SHA-256$%' as scram from pg_authid
       where rolname = '${moduleRole(url, 'fixture').role}'`,
    );
    expect(rows).toEqual([{ scram: true }]);
  });

  it('is safe to rerun: each migration is applied once and the rows stay', async () => {
    await setUpModules(db, url, [FIXTURE]);
    const { rows } = await asModule('fixture', 'select count(*)::int as n from __bosco_migrations');
    expect(rows).toEqual([{ n: 1 }]);
    expect((await asModule('fixture', 'select count(*)::int as n from item')).rows).toEqual([
      { n: 1 },
    ]);
  });

  it('re-asserts the narrow role attributes on every start', async () => {
    await asAdmin(`alter role "${moduleRole(url, 'fixture').role}" inherit createrole`);
    await setUpModules(db, url, [FIXTURE]);
    const { rows } = await asAdmin(
      `select rolinherit, rolcreaterole from pg_roles
       where rolname = '${moduleRole(url, 'fixture').role}'`,
    );
    expect(rows).toEqual([{ rolinherit: false, rolcreaterole: false }]);
  });

  it('refuses to start on a module role someone widened beyond what it may reset', async () => {
    const role = moduleRole(url, 'fixture').role;
    await asAdmin(`alter role "${role}" createdb`);
    try {
      await expect(setUpModules(db, url, [FIXTURE])).rejects.toThrow(/createdb/);
    } finally {
      await asAdmin(`alter role "${role}" nocreatedb`);
    }
  });

  it('gives up waiting for another instance holding the lock, after the lock timeout', async () => {
    const holder = new pg.Client({ connectionString: url });
    await holder.connect();
    try {
      await holder.query(`select pg_advisory_lock(hashtext('bosco.modules'))`);
      await expect(setUpModules(db, url, [FIXTURE], 200)).rejects.toMatchObject({
        cause: { code: '55P03' },
      });
    } finally {
      await holder.end();
    }
  });

  it('works for an app user with CREATEROLE and CREATE on the database, not superuser', async () => {
    const appUser = `bosco_app_${randomUUID().replaceAll('-', '').slice(0, 12)}`;
    const database = new URL(url).pathname.slice(1);
    await asAdmin(`create role "${appUser}" login createrole password 'app-secret'`);
    await asAdmin(`grant create on database "${database}" to "${appUser}"`);
    const appUrl = new URL(url);
    appUrl.username = appUser;
    appUrl.password = 'app-secret';
    roleNames.push(moduleRole(appUrl.toString(), 'second').role, appUser);
    const appDb = createDatabase(appUrl.toString());
    try {
      await setUpModules(appDb, appUrl.toString(), [{ name: 'second', migrationsFolder }]);
    } finally {
      await closeDatabase(appDb);
    }
    const client = new pg.Client({
      connectionString: moduleRole(appUrl.toString(), 'second').connectionString,
    });
    await client.connect();
    try {
      expect((await client.query('select count(*)::int as n from item')).rows).toEqual([{ n: 0 }]);
    } finally {
      await client.end();
    }
    // The app user owns the schema it created; drop it so the app user's role can go.
    await asAdmin(`drop schema module_second cascade; drop owned by "${appUser}"`);
  });
});

describe('moduleRole', () => {
  it('derives a role per database and module, and a password the URL alone does not give', () => {
    const a = moduleRole('postgres://app:secret@host:5432/one', 'notes');
    const b = moduleRole('postgres://app:secret@host:5432/two', 'notes');
    const c = moduleRole('postgres://app:other@host:5432/one', 'notes');
    expect(a.role).toMatch(/^bosco_m_[0-9a-f]{8}_notes$/);
    expect(a.role).not.toBe(b.role);
    expect(a.schema).toBe('module_notes');
    const password = new URL(a.connectionString).password;
    expect(password).toMatch(/^[0-9a-f]{64}$/);
    expect(new URL(c.connectionString).password).not.toBe(password);
    expect(new URL(a.connectionString).username).toBe(a.role);
  });

  it('refuses an app connection string without a password: the derived one would be public', () => {
    expect(() => moduleRole('postgres://app@host:5432/db', 'notes')).toThrow(/password/);
  });

  it('maps hyphens to underscores and refuses a malformed name', () => {
    expect(moduleRole('postgres://app:s@h/db', 'example-notes').schema).toBe(
      'module_example_notes',
    );
    for (const name of ['', 'Notes', '1notes', 'a_b', 'a--b', 'a-', 'x'.repeat(41)]) {
      expect(() => moduleRole('postgres://app:s@h/db', name)).toThrow(/module name/);
    }
  });
});
