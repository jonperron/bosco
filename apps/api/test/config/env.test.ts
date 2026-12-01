import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import path from 'node:path';
import { tmpdir } from 'node:os';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { ENV_KEYS, EnvValidationError, loadEnv, validateEnv } from '@/config/env.js';

const tempDirs: string[] = [];

// Snapshot of original environment values to restore after tests
let originalEnvValues: Record<string, string | undefined> = {};

beforeEach(() => {
  // Snapshot current environment values before each test
  originalEnvValues = {};
  for (const key of ENV_KEYS) {
    originalEnvValues[key] = process.env[key];
  }
});

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
  // Restore original environment values after each test
  for (const key of ENV_KEYS) {
    if (originalEnvValues[key] === undefined) {
      delete process.env[key];
    } else {
      process.env[key] = originalEnvValues[key];
    }
  }
});

function writeTempEnvFile(content: string): string {
  const dir = mkdtempSync(path.join(tmpdir(), 'bosco-env-'));
  tempDirs.push(dir);
  const envFile = path.join(dir, '.env');
  writeFileSync(envFile, content);
  return envFile;
}

// The variables Google mode requires, with placeholder values.
const REQUIRED = {
  GOOGLE_AUTH_ENABLED: 'true',
  DATABASE_URL: 'postgres://user:secret@db.invalid:5432/bosco',
  GOOGLE_CLIENT_ID: 'client-id.apps.googleusercontent.invalid',
  GOOGLE_CLIENT_SECRET: 'client-secret',
  GOOGLE_WORKSPACE_DOMAIN: 'Example.TEST',
  PUBLIC_URL: 'https://bosco.example.test/',
};

const RETENTION_DEFAULTS = {
  AUDIT_LOG_RETENTION_DAYS: 365,
  DEPARTED_PEOPLE_RETENTION_DAYS: null,
  MODULE_RETENTION_DAYS: {},
  JOB_RETENTION_DAYS: 7,
};

const REQUIRED_PARSED = {
  GOOGLE_AUTH_ENABLED: true,
  HOST: null,
  DATABASE_URL: REQUIRED.DATABASE_URL,
  GOOGLE_CLIENT_ID: REQUIRED.GOOGLE_CLIENT_ID,
  GOOGLE_CLIENT_SECRET: REQUIRED.GOOGLE_CLIENT_SECRET,
  GOOGLE_WORKSPACE_DOMAIN: 'example.test',
  PUBLIC_URL: 'https://bosco.example.test',
  BOSCO_MASTER_KEY_FILE: null,
  ...RETENTION_DEFAULTS,
};

const GOOGLE_KEYS = [
  'GOOGLE_CLIENT_ID',
  'GOOGLE_CLIENT_SECRET',
  'GOOGLE_WORKSPACE_DOMAIN',
  'PUBLIC_URL',
] as const;

describe('validateEnv', () => {
  it('reads BOSCO_MODULES as a trimmed comma list without duplicates, empty by default', () => {
    expect(validateEnv(REQUIRED).BOSCO_MODULES).toEqual([]);
    expect(
      validateEnv({ ...REQUIRED, BOSCO_MODULES: ' example-notes, other ,,example-notes' })
        .BOSCO_MODULES,
    ).toEqual(['example-notes', 'other']);
  });

  it('reads BOSCO_CURRENCY as an ISO 4217 code, EUR by default', () => {
    expect(validateEnv(REQUIRED).BOSCO_CURRENCY).toBe('EUR');
    expect(validateEnv({ ...REQUIRED, BOSCO_CURRENCY: ' USD ' }).BOSCO_CURRENCY).toBe('USD');
    for (const bad of ['euro', 'usd']) {
      expect(() => validateEnv({ ...REQUIRED, BOSCO_CURRENCY: bad })).toThrow(
        /BOSCO_CURRENCY must be a three-letter ISO 4217 code/,
      );
    }
  });

  it('rejects a malformed module name in BOSCO_MODULES naming it', () => {
    expect(() => validateEnv({ ...REQUIRED, BOSCO_MODULES: 'notes,Bad_Name' })).toThrow(
      /BOSCO_MODULES: "Bad_Name"/,
    );
  });

  it('defaults PORT to 3000 and Swagger UI to off when absent', () => {
    expect(validateEnv({ ...REQUIRED })).toEqual({
      PORT: 3000,
      WEB_DIST: null,
      API_DOCS_ENABLED: false,
      ONE_ON_ONE_SHARING: false,
      BOSCO_MODULES: [],
      BOSCO_CURRENCY: 'EUR',
      ...REQUIRED_PARSED,
    });
  });

  it('normalises a valid environment', () => {
    expect(
      validateEnv({
        ...REQUIRED,
        PORT: '4000',
        WEB_DIST: '/srv/bosco/web',
        API_DOCS_ENABLED: 'TRUE',
      }),
    ).toEqual({
      PORT: 4000,
      WEB_DIST: '/srv/bosco/web',
      API_DOCS_ENABLED: true,
      ONE_ON_ONE_SHARING: false,
      BOSCO_MODULES: [],
      BOSCO_CURRENCY: 'EUR',
      ...REQUIRED_PARSED,
    });
  });

  it.each(['DATABASE_URL', ...GOOGLE_KEYS])(
    'fails fast when %s is missing or blank in Google mode',
    (key) => {
      expect(() => validateEnv({ ...REQUIRED, [key]: undefined })).toThrowError(
        new RegExp(`${key} is required`),
      );
      expect(() => validateEnv({ ...REQUIRED, [key]: '  ' })).toThrowError(
        new RegExp(`${key} is required`),
      );
    },
  );

  it('lists every missing variable at once', () => {
    expect(() => validateEnv({ GOOGLE_AUTH_ENABLED: 'true' })).toThrowError(
      /DATABASE_URL.*GOOGLE_CLIENT_ID/,
    );
  });

  it('fails fast without DATABASE_URL in local mode too', () => {
    expect(() => validateEnv({})).toThrowError(/DATABASE_URL is required/);
  });

  it('defaults to local mode on the loopback host, with no Google variable', () => {
    expect(validateEnv({ DATABASE_URL: REQUIRED.DATABASE_URL })).toEqual({
      PORT: 3000,
      WEB_DIST: null,
      API_DOCS_ENABLED: false,
      ONE_ON_ONE_SHARING: false,
      BOSCO_MODULES: [],
      BOSCO_CURRENCY: 'EUR',
      GOOGLE_AUTH_ENABLED: false,
      HOST: '127.0.0.1',
      DATABASE_URL: REQUIRED.DATABASE_URL,
      GOOGLE_CLIENT_ID: null,
      GOOGLE_CLIENT_SECRET: null,
      GOOGLE_WORKSPACE_DOMAIN: null,
      PUBLIC_URL: null,
      BOSCO_MASTER_KEY_FILE: null,
      ...RETENTION_DEFAULTS,
    });
    expect(
      validateEnv({ DATABASE_URL: REQUIRED.DATABASE_URL, GOOGLE_AUTH_ENABLED: 'false' }),
    ).toMatchObject({ GOOGLE_AUTH_ENABLED: false });
  });

  it.each(GOOGLE_KEYS)('refuses %s while Google sign-in is off', (key) => {
    expect(() =>
      validateEnv({ DATABASE_URL: REQUIRED.DATABASE_URL, [key]: REQUIRED[key] }),
    ).toThrowError(new RegExp(`${key} is set but GOOGLE_AUTH_ENABLED is not true`));
  });

  it('rejects a malformed GOOGLE_AUTH_ENABLED naming the variable', () => {
    expect(() => validateEnv({ ...REQUIRED, GOOGLE_AUTH_ENABLED: 'yes' })).toThrowError(
      /GOOGLE_AUTH_ENABLED must be true or false/,
    );
  });

  it.each(['127.0.0.1', '::1'])('accepts the loopback HOST %s in local mode', (host) => {
    expect(validateEnv({ DATABASE_URL: REQUIRED.DATABASE_URL, HOST: host }).HOST).toBe(host);
  });

  it.each(['0.0.0.0', '::', '127.0.0.2', '192.168.1.10', 'localhost', 'bosco.example.test'])(
    'refuses to listen on %s in local mode',
    (host) => {
      expect(() => validateEnv({ DATABASE_URL: REQUIRED.DATABASE_URL, HOST: host })).toThrowError(
        /HOST must be a loopback address/,
      );
    },
  );

  it('lets Google mode listen on any HOST', () => {
    expect(validateEnv({ ...REQUIRED, HOST: '0.0.0.0' }).HOST).toBe('0.0.0.0');
  });

  it.each([
    ['http://bosco.example.test', 'https'],
    ['not a url', 'URL'],
    ['https://bosco.example.test/app', 'origin'],
    ['https://user:pw@bosco.example.test', 'origin'],
  ])('rejects PUBLIC_URL %s', (value, message) => {
    expect(() => validateEnv({ ...REQUIRED, PUBLIC_URL: value })).toThrowError(
      new RegExp(`PUBLIC_URL.*${message}`),
    );
  });

  it.each(['http://localhost:3000', 'http://127.0.0.1:3000'])(
    'accepts plain HTTP on the loopback host %s',
    (value) => {
      expect(validateEnv({ ...REQUIRED, PUBLIC_URL: value }).PUBLIC_URL).toBe(value);
    },
  );

  it.each([
    '@example.test',
    '-example.test',
    'example-.test',
    'example.-test',
    `${'a'.repeat(64)}.test`,
  ])('rejects the GOOGLE_WORKSPACE_DOMAIN %s, which Google can never send as hd', (domain) => {
    expect(() => validateEnv({ ...REQUIRED, GOOGLE_WORKSPACE_DOMAIN: domain })).toThrowError(
      /GOOGLE_WORKSPACE_DOMAIN/,
    );
  });

  it('accepts a 63-character label, the DNS maximum', () => {
    const domain = `${'a'.repeat(63)}.test`;
    expect(
      validateEnv({ ...REQUIRED, GOOGLE_WORKSPACE_DOMAIN: domain }).GOOGLE_WORKSPACE_DOMAIN,
    ).toBe(domain);
  });

  it('accepts a hyphen inside a domain label', () => {
    expect(
      validateEnv({ ...REQUIRED, GOOGLE_WORKSPACE_DOMAIN: 'my-company.example' })
        .GOOGLE_WORKSPACE_DOMAIN,
    ).toBe('my-company.example');
  });

  it('rejects a malformed PORT naming the variable', () => {
    expect(() => validateEnv({ ...REQUIRED, PORT: 'not-a-port' })).toThrowError(EnvValidationError);
    expect(() => validateEnv({ ...REQUIRED, PORT: '3000abc' })).toThrowError(/PORT/);
  });

  it('rejects an out-of-range PORT', () => {
    expect(() => validateEnv({ ...REQUIRED, PORT: '70000' })).toThrowError(EnvValidationError);
    expect(() => validateEnv({ ...REQUIRED, PORT: '0' })).toThrowError(EnvValidationError);
  });

  it('rejects a malformed API_DOCS_ENABLED naming the variable', () => {
    expect(() => validateEnv({ ...REQUIRED, API_DOCS_ENABLED: 'maybe' })).toThrowError(
      /API_DOCS_ENABLED/,
    );
  });

  it('turns 1:1 sharing on only when ONE_ON_ONE_SHARING is true, and rejects other values', () => {
    expect(validateEnv({ ...REQUIRED, ONE_ON_ONE_SHARING: 'true' }).ONE_ON_ONE_SHARING).toBe(true);
    expect(validateEnv({ ...REQUIRED, ONE_ON_ONE_SHARING: '' }).ONE_ON_ONE_SHARING).toBe(false);
    expect(() => validateEnv({ ...REQUIRED, ONE_ON_ONE_SHARING: 'yes' })).toThrowError(
      /ONE_ON_ONE_SHARING must be true or false/,
    );
  });

  it('reads the master key file path, trimmed; null when absent or blank', () => {
    const read = (value: string | undefined) =>
      validateEnv({ ...REQUIRED, BOSCO_MASTER_KEY_FILE: value }).BOSCO_MASTER_KEY_FILE;
    expect(read(' /run/secrets/bosco-master-key ')).toBe('/run/secrets/bosco-master-key');
    expect(read(undefined)).toBeNull();
    expect(read('  ')).toBeNull();
  });

  it('normalises a WEB_DIST with surrounding whitespace', () => {
    expect(validateEnv({ ...REQUIRED, WEB_DIST: '  /srv/bosco/web  ' }).WEB_DIST).toBe(
      '/srv/bosco/web',
    );
  });

  it('normalises a blank WEB_DIST to null', () => {
    expect(validateEnv({ ...REQUIRED, WEB_DIST: '   ' }).WEB_DIST).toBeNull();
  });
});

describe('retention settings', () => {
  it('reads day counts and off', () => {
    const env = validateEnv({
      ...REQUIRED,
      AUDIT_LOG_RETENTION_DAYS: ' OFF ',
      DEPARTED_PEOPLE_RETENTION_DAYS: '30',
      MODULE_RETENTION_DAYS: ' example-notes:90 , career:off ,',
      JOB_RETENTION_DAYS: '2',
    });
    expect(env).toMatchObject({
      AUDIT_LOG_RETENTION_DAYS: null,
      DEPARTED_PEOPLE_RETENTION_DAYS: 30,
      MODULE_RETENTION_DAYS: { 'example-notes': 90 },
      JOB_RETENTION_DAYS: 2,
    });
  });

  it.each([
    ['AUDIT_LOG_RETENTION_DAYS', '0'],
    ['AUDIT_LOG_RETENTION_DAYS', '-1'],
    ['AUDIT_LOG_RETENTION_DAYS', '1.5'],
    ['AUDIT_LOG_RETENTION_DAYS', '10000'],
    ['DEPARTED_PEOPLE_RETENTION_DAYS', 'never'],
    ['JOB_RETENTION_DAYS', 'off'],
    ['JOB_RETENTION_DAYS', '0'],
    ['MODULE_RETENTION_DAYS', 'example-notes'],
    ['MODULE_RETENTION_DAYS', 'Bad_Name:3'],
    ['MODULE_RETENTION_DAYS', 'career:0'],
    ['MODULE_RETENTION_DAYS', 'career:3,career:4'],
  ])('refuses %s=%s naming the variable', (key, value) => {
    expect(() => validateEnv({ ...REQUIRED, [key]: value })).toThrowError(new RegExp(key));
  });
});

describe('loadEnv', () => {
  // The beforeEach/afterEach at the top level already snapshot and restore
  // environment values, so we don't need to do anything here.
  // The original values are preserved across tests.

  it('reads a .env file and validates the merged environment', () => {
    const envFile = writeTempEnvFile('PORT=4567\nAPI_DOCS_ENABLED=true\n');

    expect(loadEnv(envFile)).toMatchObject({
      PORT: 4567,
      WEB_DIST: null,
      API_DOCS_ENABLED: true,
      ONE_ON_ONE_SHARING: false,
    });
  });

  it('tolerates a missing .env file and falls back to the shell env', () => {
    delete process.env['PORT'];
    expect(loadEnv(path.join(tempDirs[0] ?? tmpdir(), 'nonexistent.env'))).toMatchObject({
      PORT: 3000,
    });
  });

  it('fails on a malformed .env value instead of booting silently', () => {
    const envFile = writeTempEnvFile('PORT=70000\n');

    expect(() => loadEnv(envFile)).toThrowError(EnvValidationError);
  });
});
