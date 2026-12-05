import { createHash, createHmac } from 'node:crypto';

// Module roles: the name rules and the role derivation the Rust core uses too
// (crates/bosco-db/src/modules.rs; crates/bosco-db/tests/modules.rs compares both). Test fixtures
// connect as a module's role with it. The module migrator is the Rust one.

/** The Postgres identity of a module: its own role, its own schema, and how to connect as it. */
export interface ModuleRole {
  readonly role: string;
  readonly schema: string;
  readonly connectionString: string;
}

// Lowercase words joined by single hyphens; 40 characters keep the role name under 63 bytes.
const MODULE_NAME = /^[a-z][a-z0-9]*(-[a-z0-9]+)*$/;
const MAX_NAME_LENGTH = 40;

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
