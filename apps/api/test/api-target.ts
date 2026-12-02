import type { INestApplication } from '@nestjs/common';
import request from 'supertest';

/**
 * Base URL of a separately started API server (URL mode, `pnpm test:blackbox`). Unset, the
 * suite builds the app in process. See openwiki/workflows/black-box-api-tests.md.
 */
export const API_URL = process.env['BOSCO_API_URL'] || undefined;

/** True in URL mode: no app is built in process, tests talk HTTP to API_URL only. */
export const blackBox = API_URL !== undefined;

/** The in-process app, undefined in URL mode. */
export type AppUnderTest = INestApplication | undefined;

/** Requests to the server under test: API_URL in URL mode, else the in-process app. */
export function api(app: INestApplication | undefined): ReturnType<typeof request> {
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
