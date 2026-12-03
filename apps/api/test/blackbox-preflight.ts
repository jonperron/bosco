import { createDatabase, createSession, upsertAccountFromOidc } from '@bosco/db';

import { api, assertDisposableDatabase, STUB_ISSUER_URL } from './api-target.js';
import { STUB_CLIENT_ID } from './auth/stub-issuer.js';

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
    if (STUB_ISSUER_URL !== undefined) await assertServerUsesStubIssuer(STUB_ISSUER_URL);
  } finally {
    await db.$client.end();
  }
}

/** The sign-in tests need the server to send logins to the standalone stub, as its client. */
async function assertServerUsesStubIssuer(stubUrl: string): Promise<void> {
  const issuer = new URL(stubUrl).origin;
  const login = await api(undefined).get('/api/auth/login').timeout(10_000);
  const location = URL.parse(String(login.headers['location']));
  if (
    login.status !== 302 ||
    location?.href.startsWith(`${issuer}/authorize?`) !== true ||
    location.searchParams.get('client_id') !== STUB_CLIENT_ID
  ) {
    throw new Error(
      `GET /api/auth/login did not redirect to ${issuer}/authorize as ${STUB_CLIENT_ID}: start ` +
        `the stub (pnpm stub-issuer) first, then the server with BOSCO_TEST_OIDC_ISSUER=${issuer}` +
        ` and GOOGLE_CLIENT_ID=${STUB_CLIENT_ID}.`,
    );
  }
}
