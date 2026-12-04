import { existsSync } from 'node:fs';
import path from 'node:path';

import type { INestApplication } from '@nestjs/common';
import request from 'supertest';

/**
 * Base URL of a separately started API server (URL mode, `pnpm test:blackbox`). Unset, the
 * suite builds the app in process. See openwiki/workflows/black-box-api-tests.md.
 */
export const API_URL = process.env['BOSCO_API_URL'] || undefined;

/** Written by the black-box runner into the scratch WEB_DIST it creates. */
const DISPOSABLE_MARKER = '.bosco-blackbox-disposable';

/** True in URL mode: no app is built in process, tests talk HTTP to API_URL only. */
export const blackBox = API_URL !== undefined;

/**
 * False when no pg-boss worker runs module jobs (the Rust black-box run: Nest's workers run them
 * until lot R6), so the scenarios that wait for `person.handed-over` to be handled are skipped.
 */
export const jobWorker = process.env['BOSCO_TEST_NO_JOB_WORKER'] !== '1';

/**
 * URL mode: the standalone stub issuer the server signs in through (`pnpm stub-issuer`, same
 * BOSCO_TEST_OIDC_ISSUER as the server). Unset, the sign-in tests are skipped in URL mode.
 */
export const STUB_ISSUER_URL = process.env['BOSCO_TEST_OIDC_ISSUER'] || undefined;

/**
 * URL mode: the WEB_DIST directory of the server under test (BOSCO_BLACKBOX_WEB_DIST), which must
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

/** False in URL mode against a server started without a web distribution to write into. */
export const servesWebDist = !blackBox || BLACKBOX_WEB_DIST !== undefined;

/** URL mode writes to and empties DATABASE_URL: only a database named for tests is accepted. */
export function assertDisposableDatabase(url: string | undefined): string {
  // The root .env DATABASE_URL may be a real one.
  if (url === undefined || !/test|blackbox/i.test(new URL(url).pathname)) {
    throw new Error(
      'URL mode empties DATABASE_URL: its database name must contain test or blackbox.',
    );
  }
  return url;
}

/** The in-process app, undefined in URL mode. */
export type AppUnderTest = INestApplication | undefined;

/** Requests to the server under test: API_URL in URL mode, else the in-process app. */
export function api(app: AppUnderTest): ReturnType<typeof request> {
  if (API_URL !== undefined) return request(API_URL);
  if (app === undefined) throw new Error('No app under test: build it with inProcess() first.');
  return request(app.getHttpServer());
}

/** Builds the in-process app, or nothing in URL mode: the server under test runs elsewhere. */
export async function inProcess<T>(build: () => Promise<T>): Promise<T | undefined> {
  return blackBox ? undefined : build();
}

/** The in-process app, in a test skipped in URL mode (it reads the app's internals). */
export function required<T>(app: T | undefined): T {
  if (app === undefined)
    throw new Error('This test needs the in-process app: skip it in URL mode.');
  return app;
}
