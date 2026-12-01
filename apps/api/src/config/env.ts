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
