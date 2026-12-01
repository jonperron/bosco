import { createHash, createHmac, pbkdf2Sync } from 'node:crypto';
import { sql } from 'drizzle-orm';
import { drizzle, type NodePgDatabase } from 'drizzle-orm/node-postgres';
import { readMigrationFiles } from 'drizzle-orm/migrator';
import type { Database } from './client.js';

/** What the core needs to set a module up: its name and its Drizzle migrations folder. */
export interface ModuleSetup {
  readonly name: string;
  readonly migrationsFolder: string;
}

/** The Postgres identity of a module: its own role, its own schema, and how to connect as it. */
export interface ModuleRole {
  readonly role: string;
  readonly schema: string;
  readonly connectionString: string;
}

// Lowercase words joined by single hyphens; 40 characters keep the role name under 63 bytes.
const MODULE_NAME = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/;
const MAX_NAME_LENGTH = 40;
const SCRAM_ITERATIONS = 4096;
// Bounded waits: a hung instance fails the others' startup loudly instead of blocking it forever.
const LOCK_TIMEOUT_MS = 120_000;
const MIGRATION_TIMEOUT_MS = 120_000;
const ROLE_ATTRIBUTES = sql.raw(
  'login noinherit nosuperuser nocreatedb nocreaterole noreplication nobypassrls',
);
// Re-asserted on every start. A CREATEROLE app user may not touch the others, so they are checked.
const ROLE_RESET = sql.raw('login noinherit nocreaterole');

export function isModuleName(name: string): boolean {
  return name.length <= MAX_NAME_LENGTH && MODULE_NAME.test(name);
}

export function assertModuleName(name: string): void {
  if (!isModuleName(name)) {
    throw new Error(
      `Invalid module name "${name}": lowercase letters and digits in words joined by single ` +
        `hyphens, starting with a letter, at most ${MAX_NAME_LENGTH} characters.`,
    );
  }
}

function hmac(key: string, message: string): Buffer {
  return createHmac('sha256', key).update(message).digest();
}

/**
 * Derives the module's role and credentials from the app's connection string. The role name
 * carries a hash of the database name, as roles are shared by every database of the cluster. The
 * password is an HMAC keyed by the app user's password: stable across restarts and instances, and
 * unknown to anyone who does not already hold the app's own, stronger, credentials.
 */
export function moduleRole(appConnectionString: string, name: string): ModuleRole {
  assertModuleName(name);
  const url = new URL(appConnectionString);
  const appUser = decodeURIComponent(url.username);
  const appPassword = decodeURIComponent(url.password);
  // Without it the HMAC key would be empty, and anyone could compute every module's password.
  if (appPassword === '') {
    throw new Error('DATABASE_URL must carry the password of its user when modules are enabled.');
  }
  // libpq connects to the database named after the user when the URL names none.
  const database = decodeURIComponent(url.pathname.slice(1)) || appUser;
  const suffix = name.replaceAll('-', '_');
  const databaseTag = createHash('sha256').update(database).digest('hex').slice(0, 8);
  const role = `bosco_m_${databaseTag}_${suffix}`;
  const password = hmac(appPassword, `bosco-module-role:${database}:${name}`).toString('hex');
  const moduleUrl = new URL(url);
  moduleUrl.username = role;
  moduleUrl.password = password;
  return { role, schema: `module_${suffix}`, connectionString: moduleUrl.toString() };
}

/**
 * The SCRAM-SHA-256 verifier of the password (RFC 5802, Postgres' stored format). Sending it in
 * place of the password keeps the plain password out of any server log of the statement. The salt
 * is derived too, so a rerun stores the same verifier.
 */
function scramVerifier(password: string): string {
  const salt = hmac(password, 'bosco-module-role-salt').subarray(0, 16);
  const salted = pbkdf2Sync(password, salt, SCRAM_ITERATIONS, 32, 'sha256');
  const clientKey = createHmac('sha256', salted).update('Client Key').digest();
  const serverKey = createHmac('sha256', salted).update('Server Key').digest();
  const stored = createHash('sha256').update(clientKey).digest();
  return (
    `SCRAM-SHA-256$${SCRAM_ITERATIONS}:${salt.toString('base64')}` +
    `$${stored.toString('base64')}:${serverKey.toString('base64')}`
  );
}

/**
 * A Drizzle client connected as the module's role; close it with `db.$client.end()`. With
 * `timeoutMs`, every statement and lock wait is bounded (Postgres cancels it past the bound).
 */
export function createModuleDatabase(connectionString: string, timeoutMs?: number) {
  // shortcut: 4 connections per module, enough for v0 traffic; make it configurable when needed.
  const bounds =
    timeoutMs === undefined ? {} : { statement_timeout: timeoutMs, lock_timeout: timeoutMs };
  return drizzle({
    connection: { connectionString, connectionTimeoutMillis: 10_000, max: 4, ...bounds },
  });
}

export type ModuleDatabase = ReturnType<typeof createModuleDatabase>;

/** Whether the module's role and schema exist: false for a module never enabled on this install. */
export async function isModuleSetUp(db: Database, { role, schema }: ModuleRole): Promise<boolean> {
  const { rows } = await db.execute(
    sql`select 1 from pg_roles r join pg_namespace n on n.nspname = ${schema}
      where r.rolname = ${role}`,
  );
  return rows.length > 0;
}

/**
 * Creates or refreshes each module's role and schema, then applies its pending migrations as
 * that role. Needs an app user with CREATEROLE and CREATE on the database. Instances starting
 * together queue on an advisory lock. Never drops anything: a disabled module keeps its data.
 */
export async function setUpModules(
  db: Database,
  appConnectionString: string,
  modules: readonly ModuleSetup[],
  lockTimeoutMs = LOCK_TIMEOUT_MS,
): Promise<void> {
  if (modules.length === 0) return;
  const client = await db.$client.connect();
  try {
    const locked = drizzle({ client });
    await locked.execute(sql`select set_config('lock_timeout', ${`${lockTimeoutMs}ms`}, false)`);
    await locked.execute(sql`select pg_advisory_lock(hashtext('bosco.modules'))`);
    for (const module of modules) {
      const identity = moduleRole(appConnectionString, module.name);
      await provisionRole(locked, identity);
      await migrateModule(identity, module.migrationsFolder);
    }
  } finally {
    // Destroying the connection releases the lock, even after a failure.
    client.release(true);
  }
}

async function provisionRole(db: NodePgDatabase, { role, schema, connectionString }: ModuleRole) {
  const roleId = sql.identifier(role);
  const schemaId = sql.identifier(schema);
  const existing = await db.execute<{ widened: boolean }>(
    sql`select rolsuper or rolcreatedb or rolreplication or rolbypassrls as widened from pg_roles
      where rolname = ${role}`,
  );
  const found = existing.rows[0];
  if (found === undefined) await db.execute(sql`create role ${roleId} ${ROLE_ATTRIBUTES}`);
  if (found?.widened === true) {
    throw new Error(
      `Module role ${role} has superuser, createdb, replication or bypassrls: remove them.`,
    );
  }
  await db.execute(sql`alter role ${roleId} ${ROLE_RESET}`);
  // DDL takes no bind parameters; the verifier is base64 and '$' only, never a quote.
  const verifier = scramVerifier(decodeURIComponent(new URL(connectionString).password));
  await db.execute(sql`alter role ${roleId} password ${sql.raw(`'${verifier}'`)}`);
  // Unqualified names in the module's migrations and queries land in its own schema.
  await db.execute(sql`alter role ${roleId} set search_path = ${schemaId}`);
  await db.execute(sql`create schema if not exists ${schemaId}`);
  await db.execute(sql`grant usage, create on schema ${schemaId} to ${roleId}`);
}

/**
 * Drizzle's own migrator starts with CREATE SCHEMA IF NOT EXISTS, which needs CREATE on the
 * database even when the schema exists; the module role must not hold it. Same journal logic.
 */
async function migrateModule({ connectionString }: ModuleRole, migrationsFolder: string) {
  const moduleDb = createModuleDatabase(connectionString);
  try {
    const migrations = readMigrationFiles({ migrationsFolder });
    await moduleDb.execute(sql`create table if not exists __bosco_migrations (
      id serial primary key, hash text not null, created_at bigint not null)`);
    await moduleDb.transaction(async (tx) => {
      await tx.execute(
        sql`select set_config('statement_timeout', ${`${MIGRATION_TIMEOUT_MS}ms`}, true)`,
      );
      const applied = await tx.execute<{ created_at: string }>(
        sql`select created_at from __bosco_migrations order by created_at desc limit 1`,
      );
      const last = Number(applied.rows[0]?.created_at ?? -1);
      for (const migration of migrations) {
        if (migration.folderMillis <= last) continue;
        for (const statement of migration.sql) await tx.execute(sql.raw(statement));
        await tx.execute(sql`insert into __bosco_migrations (hash, created_at)
          values (${migration.hash}, ${migration.folderMillis})`);
      }
    });
  } finally {
    await moduleDb.$client.end();
  }
}
