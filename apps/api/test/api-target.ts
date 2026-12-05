import { existsSync } from 'node:fs';
import path from 'node:path';

import request from 'supertest';

/**
 * Base URL of the separately started API server under test (`pnpm test:integration` starts the
 * Rust binary). See openwiki/workflows/black-box-api-tests.md.
 */
const API_URL = process.env['BOSCO_API_URL'] || undefined;

/** Written by the black-box runner into the scratch WEB_DIST it creates. */
const DISPOSABLE_MARKER = '.bosco-blackbox-disposable';

/**
 * The standalone stub issuer the server signs in through (`pnpm stub-issuer`, same
 * BOSCO_TEST_OIDC_ISSUER as the server). Unset, the sign-in tests are skipped.
 */
export const STUB_ISSUER_URL = process.env['BOSCO_TEST_OIDC_ISSUER'] || undefined;

/**
 * The WEB_DIST directory of the server under test (BOSCO_BLACKBOX_WEB_DIST), which must
 * sit under a dot segment. The web-serving tests write their fixture files into it; unset, they
 * are skipped.
 */
export const BLACKBOX_WEB_DIST = disposableWebDist(process.env['BOSCO_BLACKBOX_WEB_DIST']);

/** The tests overwrite index.html there: only the runner's own scratch copy is accepted. */
function disposableWebDist(dir: string | undefined): string | undefined {
  if (!dir) return undefined;
  if (!existsSync(path.join(dir, DISPOSABLE_MARKER))) {
    throw new Error(`BOSCO_BLACKBOX_WEB_DIST ${dir} was not created by the black-box runner.`);
  }
  return dir;
}

/** The suite writes to and empties DATABASE_URL: only a database named for tests is accepted. */
export function assertDisposableDatabase(url: string | undefined): string {
  // The root .env DATABASE_URL may be a real one.
  if (url === undefined || !/test|blackbox/i.test(new URL(url).pathname)) {
    throw new Error(
      'The suite empties DATABASE_URL: its database name must contain test or blackbox.',
    );
  }
  return url;
}

/** Requests to the server under test (BOSCO_API_URL). */
export function api(): ReturnType<typeof request> {
  if (API_URL === undefined) {
    throw new Error('BOSCO_API_URL is required: run the suite through pnpm test:integration.');
  }
  return request(API_URL);
}

/** The per-account write limit of the server (crates/bosco-api/src/session/write_limit.rs). */
export const WRITE_LIMIT = 60;
