import path from 'node:path';

import { isModuleName } from '@bosco/db';
import { config as loadDotenv } from 'dotenv';

/** Every variable the socle declares in the environment. */
export const ENV_KEYS = [
  'PORT',
  'HOST',
  'WEB_DIST',
  'API_DOCS_ENABLED',
  'ONE_ON_ONE_SHARING',
  'DATABASE_URL',
  'GOOGLE_AUTH_ENABLED',
  'GOOGLE_CLIENT_ID',
  'GOOGLE_CLIENT_SECRET',
  'GOOGLE_WORKSPACE_DOMAIN',
  'PUBLIC_URL',
  'BOSCO_MASTER_KEY_FILE',
  'BOSCO_MODULES',
  'BOSCO_CURRENCY',
  'AUDIT_LOG_RETENTION_DAYS',
  'DEPARTED_PEOPLE_RETENTION_DAYS',
  'MODULE_RETENTION_DAYS',
  'JOB_RETENTION_DAYS',
] as const;

/** The variables only Google sign-in uses: required when it is on, refused when it is off. */
export const GOOGLE_KEYS = [
  'GOOGLE_CLIENT_ID',
  'GOOGLE_CLIENT_SECRET',
  'GOOGLE_WORKSPACE_DOMAIN',
  'PUBLIC_URL',
] as const;

export type GoogleKey = (typeof GOOGLE_KEYS)[number];

export interface Env {
  PORT: number;
  /** Listening address; local mode forces a loopback one. Null: every interface. */
  HOST: string | null;
  /** Directory of the built frontend to serve; null keeps the API only. */
  WEB_DIST: string | null;
  /** Serve the Swagger UI of the contract at /api/docs; false by default. */
  API_DOCS_ENABLED: boolean;
  /**
   * Off by default: an archived 1:1 note is read by its author only. On: a person's current
   * manager may also read the archived notes their previous managers wrote.
   */
  ONE_ON_ONE_SHARING: boolean;
  /** Postgres connection string; migrations run against it at startup. */
  DATABASE_URL: string;
  /** Off by default (local mode: one implicit manager, no sign-in); on: Google sign-in. */
  GOOGLE_AUTH_ENABLED: boolean;
  /** OAuth client of the Google Cloud project (Web application type). Null in local mode. */
  GOOGLE_CLIENT_ID: string | null;
  GOOGLE_CLIENT_SECRET: string | null;
  /** The company's Google Workspace domain, lowercase: only its accounts may sign in. */
  GOOGLE_WORKSPACE_DOMAIN: string | null;
  /** Public origin of the install, no trailing slash; the OIDC redirect URI derives from it. */
  PUBLIC_URL: string | null;
  /**
   * File holding the installation master key (base64), mounted in the container. Null: the API
   * runs without encryption, and creating a manager key or encrypting answers an error.
   */
  BOSCO_MASTER_KEY_FILE: string | null;
  /** Modules to mount, from a comma list; the app refuses to start on an unregistered name. */
  BOSCO_MODULES: string[];
  /** The install's one currency for amounts (training budgets), ISO 4217; EUR by default. */
  BOSCO_CURRENCY: string;
  /** Days an audit log entry is kept by the daily purge; null (off) keeps them. 365 by default. */
  AUDIT_LOG_RETENTION_DAYS: number | null;
  /**
   * Days a person with neither a current manager nor an account is kept before the daily purge
   * erases them whole, modules included; null (off, the default) keeps them.
   */
  DEPARTED_PEOPLE_RETENTION_DAYS: number | null;
  /** Retention in days per module (its `purge` hook), from `name:days` pairs; none by default. */
  MODULE_RETENTION_DAYS: Readonly<Record<string, number>>;
  /** Days pg-boss keeps finished jobs (their payloads name people); 7 by default, never off. */
  JOB_RETENTION_DAYS: number;
}

export class EnvValidationError extends Error {
  constructor(public readonly issues: string[]) {
    super(`Invalid environment: ${issues.join('; ')}`);
    this.name = 'EnvValidationError';
  }
}

function parsePort(raw: string | undefined, issues: string[]): number | null {
  if (raw === undefined) {
    return 3000;
  }
  if (!/^\d+$/.test(raw)) {
    issues.push('PORT must be a decimal integer');
    return null;
  }
  const port = Number.parseInt(raw, 10);
  if (port < 1 || port > 65535) {
    issues.push('PORT must be between 1 and 65535');
    return null;
  }
  return port;
}

function parseOptionalPath(raw: string | undefined): string | null {
  const trimmed = raw?.trim() ?? '';
  return trimmed === '' ? null : trimmed;
}

function parseBoolean(key: string, raw: string | undefined, issues: string[]): boolean | null {
  if (raw === undefined || raw.trim() === '') {
    return false;
  }
  const normalised = raw.trim().toLowerCase();
  if (normalised === 'true') {
    return true;
  }
  if (normalised === 'false') {
    return false;
  }
  issues.push(`${key} must be true or false`);
  return null;
}

/** Upper bound of a retention: its seconds still fit pg-boss's 32-bit integer columns. */
const MAX_RETENTION_DAYS = 9999;

/** A day count from 1 to MAX_RETENTION_DAYS, or `off` (null) when allowed; undefined if invalid. */
function parseDays(raw: string, allowOff: boolean): number | null | undefined {
  if (allowOff && raw.toLowerCase() === 'off') return null;
  if (!/^\d+$/.test(raw)) return undefined;
  const days = Number.parseInt(raw, 10);
  return days >= 1 && days <= MAX_RETENTION_DAYS ? days : undefined;
}

/** A retention variable: blank keeps the default; JOB_RETENTION_DAYS cannot be off. */
function parseRetention(
  key: string,
  raw: string,
  fallback: number | null,
  issues: string[],
): number | null {
  if (raw === '') return fallback;
  const allowOff = key !== 'JOB_RETENTION_DAYS';
  const days = parseDays(raw, allowOff);
  if (days !== undefined) return days;
  const off = allowOff ? ' or off' : '';
  issues.push(`${key} must be a number of days from 1 to ${MAX_RETENTION_DAYS}${off}`);
  return fallback;
}

/** `name:days` pairs, comma-separated; a module set to off is left out. */
function parseModuleRetention(raw: string, issues: string[]): Record<string, number> {
  const seen = new Set<string>();
  const entries: [string, number][] = [];
  for (const pair of raw.split(',').map((item) => item.trim())) {
    if (pair === '') continue;
    const [name = '', value = '', ...rest] = pair.split(':').map((part) => part.trim());
    const days = rest.length === 0 ? parseDays(value, true) : undefined;
    if (!isModuleName(name) || days === undefined) {
      issues.push(
        `MODULE_RETENTION_DAYS: "${pair}" must be <module>:<days>, ` +
          `days from 1 to ${MAX_RETENTION_DAYS} or off`,
      );
    } else if (seen.has(name)) {
      issues.push(`MODULE_RETENTION_DAYS names "${name}" more than once`);
    } else {
      seen.add(name);
      if (days !== null) entries.push([name, days]);
    }
  }
  return Object.fromEntries(entries);
}

/** Local mode has no sign-in: anyone who reaches the port is the manager, so only this machine may. */
function parseHost(raw: string | undefined, local: boolean, issues: string[]): string | null {
  const host = raw?.trim() ?? '';
  if (!local) return host === '' ? null : host;
  if (host === '') return '127.0.0.1';
  // IP literals only: a name such as localhost resolves through a file the API does not control.
  // Exactly the two SessionGuard accepts in Host: another 127.x would answer 403 to everything.
  if (host === '127.0.0.1' || host === '::1') return host;
  issues.push(
    'HOST must be a loopback address (127.0.0.1 or ::1) while GOOGLE_AUTH_ENABLED is off',
  );
  return null;
}

const LOOPBACK_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]']);

function parsePublicUrl(raw: string, issues: string[]): string | null {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    issues.push('PUBLIC_URL must be an absolute URL');
    return null;
  }
  // Session cookies are Secure: plain HTTP only works on the loopback host.
  if (
    url.protocol !== 'https:' &&
    !(url.protocol === 'http:' && LOOPBACK_HOSTS.has(url.hostname))
  ) {
    issues.push('PUBLIC_URL must use https (plain http only on localhost)');
    return null;
  }
  if (url.pathname !== '/' || url.search !== '' || url.hash !== '' || url.username !== '') {
    issues.push('PUBLIC_URL must be an origin, without path, query or credentials');
    return null;
  }
  return url.origin;
}

function parseDomain(raw: string, issues: string[]): string | null {
  const domain = raw.toLowerCase();
  // DNS labels: 1 to 63 letters, digits and inner hyphens.
  if (!/^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+$/.test(domain)) {
    issues.push('GOOGLE_WORKSPACE_DOMAIN must be a bare domain such as example.com');
    return null;
  }
  return domain;
}

function parseModules(raw: string, issues: string[]): string[] {
  const names = raw
    .split(',')
    .map((name) => name.trim())
    .filter((name) => name !== '');
  for (const name of names.filter((name) => !isModuleName(name))) {
    issues.push(
      `BOSCO_MODULES: "${name}" is not a module name (lowercase words joined by hyphens)`,
    );
  }
  return [...new Set(names)];
}

/**
 * Validates and normalises the environment: every variable the socle
 * declares is checked, malformed values stop the application. Unknown
 * variables of the host environment are ignored on purpose.
 */
export function validateEnv(config: Record<string, unknown>): Env {
  const issues: string[] = [];
  const read = (key: string): string => (config[key] as string | undefined)?.trim() ?? '';
  const port = parsePort(config['PORT'] as string | undefined, issues);
  const apiDocs = parseBoolean('API_DOCS_ENABLED', read('API_DOCS_ENABLED'), issues);
  const sharing = parseBoolean('ONE_ON_ONE_SHARING', read('ONE_ON_ONE_SHARING'), issues);
  const google = parseBoolean('GOOGLE_AUTH_ENABLED', read('GOOGLE_AUTH_ENABLED'), issues);
  const host = parseHost(config['HOST'] as string | undefined, google !== true, issues);
  const modules = parseModules(read('BOSCO_MODULES'), issues);
  const currency = read('BOSCO_CURRENCY') || 'EUR';
  if (!/^[A-Z]{3}$/.test(currency)) {
    issues.push('BOSCO_CURRENCY must be a three-letter ISO 4217 code in capitals, such as EUR');
  }
  const auditDays = parseRetention(
    'AUDIT_LOG_RETENTION_DAYS',
    read('AUDIT_LOG_RETENTION_DAYS'),
    365,
    issues,
  );
  const departedDays = parseRetention(
    'DEPARTED_PEOPLE_RETENTION_DAYS',
    read('DEPARTED_PEOPLE_RETENTION_DAYS'),
    null,
    issues,
  );
  const moduleDays = parseModuleRetention(read('MODULE_RETENTION_DAYS'), issues);
  const jobDays = parseRetention('JOB_RETENTION_DAYS', read('JOB_RETENTION_DAYS'), 7, issues) ?? 7;
  const databaseUrl = read('DATABASE_URL');
  if (databaseUrl === '') issues.push('DATABASE_URL is required');
  const settings: Partial<Record<GoogleKey, string>> = {};
  for (const key of GOOGLE_KEYS) {
    const value = read(key);
    if (google === true && value === '') {
      issues.push(`${key} is required`);
    } else if (google === false && value !== '') {
      // A silently ignored setting would hide a misconfigured install.
      issues.push(`${key} is set but GOOGLE_AUTH_ENABLED is not true: enable it or remove ${key}`);
    } else if (value !== '') {
      settings[key] = value;
    }
  }
  const publicUrl =
    settings.PUBLIC_URL === undefined ? null : parsePublicUrl(settings.PUBLIC_URL, issues);
  const domain =
    settings.GOOGLE_WORKSPACE_DOMAIN === undefined
      ? null
      : parseDomain(settings.GOOGLE_WORKSPACE_DOMAIN, issues);
  if (
    issues.length > 0 ||
    port === null ||
    apiDocs === null ||
    sharing === null ||
    google === null
  ) {
    throw new EnvValidationError(issues);
  }

  return {
    PORT: port,
    HOST: host,
    WEB_DIST: parseOptionalPath(config['WEB_DIST'] as string | undefined),
    API_DOCS_ENABLED: apiDocs,
    ONE_ON_ONE_SHARING: sharing,
    DATABASE_URL: databaseUrl,
    GOOGLE_AUTH_ENABLED: google,
    GOOGLE_CLIENT_ID: settings.GOOGLE_CLIENT_ID ?? null,
    GOOGLE_CLIENT_SECRET: settings.GOOGLE_CLIENT_SECRET ?? null,
    GOOGLE_WORKSPACE_DOMAIN: domain,
    PUBLIC_URL: publicUrl,
    BOSCO_MASTER_KEY_FILE: parseOptionalPath(config['BOSCO_MASTER_KEY_FILE'] as string | undefined),
    BOSCO_MODULES: modules,
    BOSCO_CURRENCY: currency,
    AUDIT_LOG_RETENTION_DAYS: auditDays,
    DEPARTED_PEOPLE_RETENTION_DAYS: departedDays,
    MODULE_RETENTION_DAYS: moduleDays,
    JOB_RETENTION_DAYS: jobDays,
  };
}

/**
 * Loads the optional .env file (cwd-independent when a path is given), then
 * validates the whole environment. Used once in main.ts before any module
 * boots; the .env file is absent in most deployments and that is normal.
 */
export function loadEnv(dotEnvPath?: string): Env {
  const resolvedPath = dotEnvPath ?? path.join(process.cwd(), '.env');
  const result = loadDotenv({ path: resolvedPath });
  const notFound = (result.error as NodeJS.ErrnoException | undefined)?.code === 'ENOENT';
  if (result.error !== undefined && !notFound) {
    throw new EnvValidationError([`could not read .env file: ${result.error.message}`]);
  }
  return validateEnv(process.env);
}
