import { execFile } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

import { generateMasterKey } from '@bosco/crypto';
import { demoData, moduleRole, seedDemoData } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import request from 'supertest';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { startEnabledModules } from '@/modules/modules.module.js';
import { REGISTERED_MODULES } from '@/modules/registry.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

// Behaviour baseline (Rust migration plan, R0): the schema a fresh install ends with and the
// GDPR export of a demo person, committed under baseline/. A drift fails here; after an intended
// change, regenerate with `pnpm baseline:update` and review the diff. The OpenAPI part of the
// baseline is apps/api/openapi.json, checked by `pnpm openapi:check`.

// Same image as docker-compose.yml and CI: a pg_dump of another major prints another dump.
const POSTGRES_IMAGE = 'postgres:19';
const BASELINE = path.resolve(import.meta.dirname, '../../../../baseline');
// Person 4 of the seed: changed manager once, so the export carries a closed attachment.
const EXPORTED_PERSON = demoData().people[3];

// The seed's dates are fixed (2024-2025, packages/db/src/seed.ts): a later one was written by
// the run, whatever the clocks say. Raise it if the seed ever gets later dates.
const SEED_CUTOFF = new Date('2026-01-01T00:00:00Z');

let url: string;
let drop: () => Promise<void>;
let app: INestApplication;
let keyDir: string;
// Restored in afterAll: vitest may reuse the worker for another integration file.
const ENV_KEYS = [
  'DATABASE_URL',
  'BOSCO_MASTER_KEY_FILE',
  'GOOGLE_AUTH_ENABLED',
  'GOOGLE_CLIENT_ID',
  'GOOGLE_CLIENT_SECRET',
  'GOOGLE_WORKSPACE_DOMAIN',
  'PUBLIC_URL',
];
const savedEnv = Object.fromEntries(ENV_KEYS.map((key) => [key, process.env[key]]));

beforeAll(async () => {
  const database = await createMigratedDatabase();
  ({ url, drop } = database);
  await seedDemoData(database.db);
  process.env['DATABASE_URL'] = url;
  // Local mode, as a demo install runs: the seeded manager is the local account's person.
  for (const key of ENV_KEYS.slice(2)) delete process.env[key];
  keyDir = mkdtempSync(path.join(tmpdir(), 'bosco-baseline-key-'));
  const keyFile = path.join(keyDir, 'master-key');
  writeFileSync(keyFile, Buffer.from(await generateMasterKey()).toString('base64'));
  process.env['BOSCO_MASTER_KEY_FILE'] = keyFile;
  // Every registered module, as the OpenAPI contract: one baseline for every install.
  app = await createApp({ enabledModules: REGISTERED_MODULES.map((module) => module.name) });
  await startEnabledModules(app);
}, 120_000);

afterAll(async () => {
  try {
    try {
      await app?.close();
    } finally {
      await drop?.();
    }
  } finally {
    for (const [key, value] of Object.entries(savedEnv)) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    if (keyDir) rmSync(keyDir, { recursive: true, force: true });
  }
}, 30_000);

/** Drops what changes from one run or machine to the next, so only schema changes show. */
function normaliseSchemaDump(dump: string, databaseUrl: string): string {
  // Module role names carry a hash of the throwaway database's name.
  const rolePrefix = moduleRole(databaseUrl, 'x').role.slice(0, -1);
  // The app user is whoever deployed; owners stay in the dump, owned by a module or by the app.
  const appUser = decodeURIComponent(new URL(databaseUrl).username);
  if (appUser === '') throw new Error('DATABASE_URL must name its user for the baseline.');
  return `${dump
    .split('\n')
    // Version headers depend on the image's minor version; \restrict keys are random per dump.
    .filter((line) => !/^-- Dumped (from|by)|^\\(un)?restrict /.test(line))
    .join('\n')
    .replaceAll(rolePrefix, 'bosco_m_<database>_')
    .replace(
      /(Owner: |OWNER TO )("(?:[^"]|"")+"|[^\s;]+)/g,
      (match, prefix: string, owner: string) =>
        owner.replace(/^"|"$/g, '').replaceAll('""', '"') === appUser
          ? `${prefix}<app user>`
          : match,
    )
    .trim()}\n`;
}

/** Replaces the values a rerun changes (timestamps of the run) with a placeholder. */
function normaliseExport(body: unknown): unknown {
  return JSON.parse(JSON.stringify(body), (_key, value: unknown) =>
    // Written during this run, not by the seed: their value is the clock's.
    typeof value === 'string' && /^\d{4}-\d\d-\d\dT/.test(value) && new Date(value) >= SEED_CUTOFF
      ? '<timestamp of the run>'
      : value,
  );
}

describe('behaviour baseline', () => {
  // A cold pull of the image can take a while; the child is killed with the test.
  it(
    'dumps the schema of a fresh install as baseline/schema.sql',
    { timeout: 120_000 },
    async () => {
      const withoutPassword = new URL(url);
      withoutPassword.password = '';
      const { stdout } = await promisify(execFile)(
        'docker',
        [
          'run',
          '--rm',
          '--network=host',
          // Name only: docker reads the value from our environment, so it stays off argv and logs.
          '--env=PGPASSWORD',
          POSTGRES_IMAGE,
          'pg_dump',
          '--schema-only',
          // pg-boss's own schema, with tables named after the day: the library's, not the contract.
          '--exclude-schema=pgboss',
          withoutPassword.toString(),
        ],
        {
          env: { ...process.env, PGPASSWORD: decodeURIComponent(new URL(url).password) },
          maxBuffer: 16 * 1024 * 1024,
          timeout: 110_000,
        },
      );

      await expect(normaliseSchemaDump(stdout, url)).toMatchFileSnapshot(
        path.join(BASELINE, 'schema.sql'),
      );
    },
  );

  it('exports a demo person as baseline/gdpr-export-demo.json', async () => {
    const response = await request(app.getHttpServer()).get(
      `/api/people/${EXPORTED_PERSON?.id}/export`,
    );

    expect(response.status).toBe(200);
    await expect(
      `${JSON.stringify(normaliseExport(response.body), null, 2)}\n`,
    ).toMatchFileSnapshot(path.join(BASELINE, 'gdpr-export-demo.json'));
  });
});
