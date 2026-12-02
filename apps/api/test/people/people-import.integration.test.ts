import { isManagedBy, person, type Database } from '@bosco/db';
import type { INestApplication } from '@nestjs/common';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { api, inProcess } from '../api-target.js';

import { createApp } from '@/app.factory.js';

import { holdPeopleLock } from '../auth/people-lock-holder.js';
import { createMigratedDatabase } from '../auth/throwaway-database.js';
import { buildRightsFixture, type RightsFixture } from '../rights/rights-fixture.js';

// Who may call the route is the rights matrix (test/rights); this file covers what it does.

const ORIGIN = 'http://localhost:3000';
const ROUTE = '/api/people/import';

let app: INestApplication | undefined;
let db: Database;
let drop: () => Promise<void>;
let url: string;
let fixture: RightsFixture;

beforeAll(async () => {
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  url = database.url;
  process.env['DATABASE_URL'] = database.url;
  app = await inProcess(() => createApp());
});

afterAll(async () => {
  await app?.close();
  await drop?.();
});

beforeEach(async () => {
  fixture = await buildRightsFixture(db);
});

const importAs = (cookie: string, csv: string, contentType = 'text/csv') =>
  api(app)
    .post(ROUTE)
    .set('Cookie', cookie)
    .set('Origin', ORIGIN)
    .set('Content-Type', contentType)
    .send(csv);

const importAsCurrent = (csv: string) => importAs(fixture.cookies.current, csv);

const personCount = async () => (await db.select().from(person)).length;

const personByEmail = async (email: string) =>
  (await db.select().from(person)).find((row) => row.email === email);

const nameOf = async (email: string) => (await personByEmail(email))?.displayName;

describe('POST /api/people/import', () => {
  it('creates new people managed by the importer and renames the ones they manage', async () => {
    const response = await importAsCurrent(
      ['email,display_name', 'TARGET@example.test,Target Renamed', 'new@example.test,  New One  ']
        .map((line) => `${line}\r\n`)
        .join(''),
    );

    expect(response.status).toBe(200);
    expect(response.body).toEqual({ created: 1, updated: 1 });
    expect(await nameOf('target@example.test')).toBe('Target Renamed');
    const created = await personByEmail('new@example.test');
    expect(created?.displayName).toBe('New One');
    expect(await isManagedBy(db, created?.id ?? '', fixture.personIds.current ?? '')).toBe(true);
  });

  it('refuses the whole file when a row names a person managed by someone else', async () => {
    const before = await personCount();
    const response = await importAsCurrent(
      [
        'display_name,email',
        'Fresh,fresh@example.test',
        'Hijack,previous@example.test',
        'X,other@example.test',
      ].join('\n'),
    );

    expect(response.status).toBe(422);
    expect(response.body).toEqual({
      statusCode: 422,
      code: 'people_csv_invalid',
      problems: [{ line: 3, code: 'not_managed' }],
    });
    expect(await personCount()).toBe(before);
    expect(await nameOf('previous@example.test')).toBe('previous');
  });

  it('refuses the manager of the importer, who would close a cycle', async () => {
    const response = await importAsCurrent('display_name,email\nBoss,nplus2@example.test\n');

    expect(response.status).toBe(422);
    expect(response.body.problems).toEqual([{ line: 2, code: 'not_managed' }]);
  });

  it('refuses a manager column: manager changes go through the handover route', async () => {
    const response = await importAsCurrent(
      'display_name,email,manager_email\nNew,new@example.test,other@example.test\n',
    );

    expect(response.status).toBe(422);
    expect(response.body.problems).toEqual([{ line: 1, code: 'invalid_header' }]);
  });

  it('applies the name and email rules of the people routes, line by line', async () => {
    const response = await importAsCurrent(
      [
        'display_name,email',
        'Spoof‮,a@example.test',
        '---,b@example.test',
        `${'x'.repeat(201)},c@example.test`,
        'Dots,d..d@example.test',
        'Dup,A@example.test',
        'Short',
        '',
      ].join('\n'),
    );

    expect(response.status).toBe(422);
    expect(response.body.problems).toEqual([
      { line: 2, code: 'display_name_invalid' },
      { line: 3, code: 'display_name_invalid' },
      { line: 4, code: 'display_name_invalid' },
      { line: 5, code: 'email_invalid' },
      { line: 6, code: 'email_duplicate' },
      { line: 7, code: 'field_count' },
    ]);
  });

  it('reports a syntax error and an empty file with their line', async () => {
    const syntax = await importAsCurrent('display_name,email\n"open,a@example.test\n');
    expect(syntax.body.problems).toEqual([{ line: 2, code: 'csv_syntax' }]);
    const empty = await importAsCurrent('');
    expect(empty.status).toBe(422);
    expect(empty.body.problems).toEqual([{ line: 1, code: 'empty_file' }]);
  });

  it('refuses more than 5000 rows', async () => {
    const rows = Array.from({ length: 5001 }, (_, index) => `P${index},p${index}@example.test`);
    const response = await importAsCurrent(['display_name,email', ...rows].join('\n'));

    expect(response.status).toBe(422);
    expect(response.body.problems).toEqual([{ line: 5002, code: 'too_many_rows' }]);
  });

  it('refuses a file padded with blank lines before parsing every one of them', async () => {
    const response = await importAsCurrent(`display_name,email\n${'\n'.repeat(10_001)}`);

    expect(response.status).toBe(422);
    expect(response.body.problems).toEqual([{ line: 10_002, code: 'too_many_rows' }]);
  });

  it.each(['\r', '\r\n'])('counts blank lines separated by %j too', async (separator) => {
    const response = await importAsCurrent(`display_name,email${separator.repeat(10_001)}`);

    expect(response.status).toBe(422);
    expect(response.body.problems).toEqual([{ line: 10_002, code: 'too_many_rows' }]);
  });

  it('accepts a file with 10000 line breaks', async () => {
    const response = await importAsCurrent(`display_name,email${'\n'.repeat(10_000)}`);

    expect(response.status).toBe(200);
  });

  it('reports an empty email as invalid, never as a duplicate of another empty one', async () => {
    const response = await importAsCurrent('display_name,email\nA,\nB,  \n');

    expect(response.body.problems).toEqual([
      { line: 2, code: 'email_invalid' },
      { line: 3, code: 'email_invalid' },
    ]);
  });

  it('answers 413 above 1 MiB, without reading the file', async () => {
    const response = await importAsCurrent(`display_name,email\n${'x'.repeat(1024 * 1024)}`);

    expect(response.status).toBe(413);
    expect(response.body).toEqual({ statusCode: 413, code: 'payload_too_large' });
  });

  it('answers 415 for a body that is not text/csv', async () => {
    const response = await importAs(
      fixture.cookies.current,
      JSON.stringify({ displayName: 'A', email: 'a@example.test' }),
      'application/json',
    );

    expect(response.status).toBe(415);
    expect(response.body).toEqual({ statusCode: 415, code: 'unsupported_media_type' });
  });

  it('refuses a write without the app Origin', async () => {
    const response = await api(app)
      .post(ROUTE)
      .set('Cookie', fixture.cookies.current)
      .set('Content-Type', 'text/csv')
      .send('display_name,email\nNew,new@example.test\n');

    expect(response.status).toBe(403);
  });

  it('answers 503 with Retry-After while another people write holds the lock', async () => {
    const release = await holdPeopleLock(url);
    try {
      const response = await importAsCurrent('display_name,email\nBlocked,blocked@example.test\n');
      expect(response.status).toBe(503);
      expect(response.headers['retry-after']).toBe('5');
      expect(response.body).toMatchObject({ statusCode: 503, code: 'people_writes_busy' });
    } finally {
      await release();
    }
  }, 15_000);
});
