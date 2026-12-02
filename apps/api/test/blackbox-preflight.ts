import { createDatabase, createSession, upsertAccountFromOidc } from '@bosco/db';

import { api, assertDisposableDatabase } from './api-target.js';

/** The modules the URL-mode server must enable (BOSCO_MODULES), sorted. */
const EXPECTED_MODULES = ['career', 'example-notes'];

/**
 * URL mode, before any file: the server must read the suite's DATABASE_URL and enable the
 * expected modules, or its 404s and empty lists would pass the negative rows for the wrong reason.
 */
export default async function preflight(): Promise<void> {
  const db = createDatabase(assertDisposableDatabase(process.env['DATABASE_URL']));
  try {
    const account = await upsertAccountFromOidc(db, {
      subject: 'sub-preflight',
      email: 'preflight@example.test',
      displayName: 'Preflight',
    });
    const { token } = await createSession(db, account.id, 60);
    const response = await api(undefined)
      .get('/api/modules')
      .set('Cookie', `__Host-bosco_session=${token}`)
      .timeout(10_000);
    if (response.status !== 200) {
      throw new Error(
        `GET /api/modules answered ${response.status}: does the server use this DATABASE_URL?`,
      );
    }
    const enabled = [...(response.body as { enabled: string[] }).enabled].sort();
    if (enabled.join() !== EXPECTED_MODULES.join()) {
      throw new Error(
        `The server enables [${enabled}]; start it with BOSCO_MODULES=career,example-notes.`,
      );
    }
  } finally {
    await db.$client.end();
  }
}
