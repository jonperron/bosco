import { account, session, upsertAccountFromOidc, type Database } from '@bosco/db';
import { Logger, type INestApplication } from '@nestjs/common';
import type { JWTPayload } from 'jose';
import request from 'supertest';
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

import { api, blackBox, inProcess, STUB_ISSUER_URL } from '../api-target.js';

import { createApp } from '@/app.factory.js';
import { AuthService } from '@/auth/auth.service.js';

import {
  connectStubIssuer,
  startStubIssuer,
  type StubGrant,
  type StubIssuer,
} from './stub-issuer.js';
import { holdPeopleLock } from './people-lock-holder.js';
import { createMigratedDatabase } from './throwaway-database.js';

// PUBLIC_URL and GOOGLE_WORKSPACE_DOMAIN come from TEST_ENV (vitest.config.ts).
const WEB_APP = 'http://localhost:3000/';
const DENIED = 'http://localhost:3000/?auth_error=denied';
const FAILED = 'http://localhost:3000/?auth_error=failed';
const ORIGIN = 'http://localhost:3000';

// URL mode signs in through the standalone stub issuer (BOSCO_TEST_OIDC_ISSUER); without it the
// separately started server trusts Google, and these tests cannot sign in.
const viaStubIssuer = it.skipIf(blackBox && STUB_ISSUER_URL === undefined);
// Spies on the server's own classes: only the in-process app can be observed that way.
const inProcessOnly = it.skipIf(blackBox);

let stub: StubIssuer;
let app: INestApplication | undefined;
let db: Database;
let drop: () => Promise<void>;
let url: string;
let codes = 0;

beforeAll(async () => {
  stub =
    blackBox && STUB_ISSUER_URL !== undefined
      ? connectStubIssuer(STUB_ISSUER_URL)
      : await startStubIssuer();
  const database = await createMigratedDatabase();
  db = database.db;
  drop = database.drop;
  url = database.url;
  process.env['DATABASE_URL'] = database.url;
  app = await inProcess(() => createApp({ oidcIssuer: stub.issuer }));
});

afterAll(async () => {
  await app?.close();
  await drop?.();
  await stub?.close();
});

beforeEach(async () => {
  await db.delete(session);
  await db.delete(account);
});

function cookiePairs(response: request.Response): string[] {
  const raw = response.headers['set-cookie'] as unknown as string[] | undefined;
  return raw ?? [];
}

function cookieNamed(response: request.Response, prefix: string): string | undefined {
  return cookiePairs(response).find((cookie) => cookie.startsWith(prefix));
}

/** A valid Google-like identity of the company domain; override any claim. */
function identity(overrides: JWTPayload = {}): JWTPayload {
  return {
    sub: 'google-subject-1',
    email: 'manager.one@example.test',
    email_verified: true,
    hd: 'example.test',
    name: 'Manager One',
    ...overrides,
  };
}

/** Runs the whole flow: login redirect, then the callback with what the stub issued. */
async function signIn(
  claims: JWTPayload,
  options: Omit<StubGrant, 'claims'> & {
    nonce?: string;
    state?: string;
    cookie?: string;
    login?: string;
  } = {},
) {
  const login = await api(app).get(options.login ?? '/api/auth/login');
  expect(login.status).toBe(302);
  const location = new URL(login.headers['location'] as string);
  const transaction = cookieNamed(login, '__Host-bosco_oidc=')?.split(';')[0] ?? '';
  const code = `code-${++codes}`;
  await stub.grant(code, location.searchParams.get('code_challenge') ?? '', {
    ...options,
    claims: { nonce: options.nonce ?? location.searchParams.get('nonce'), ...claims },
  });
  const state = options.state ?? location.searchParams.get('state') ?? '';
  const callback = await api(app)
    .get(`/api/auth/callback?code=${code}&state=${encodeURIComponent(state)}`)
    .set('Cookie', [transaction, options.cookie ?? ''].filter((pair) => pair !== '').join('; '));
  return { login, location, callback };
}

function sessionCookie(response: request.Response): string {
  return cookieNamed(response, '__Host-bosco_session=')?.split(';')[0] ?? '';
}

describe('GET /api/auth/login', () => {
  viaStubIssuer(
    'redirects to the issuer with PKCE S256, state, nonce and the domain hint',
    async () => {
      const login = await api(app).get('/api/auth/login');

      expect(login.status).toBe(302);
      const location = new URL(login.headers['location'] as string);
      expect(`${location.origin}${location.pathname}`).toBe(`${stub.issuer}/authorize`);
      const params = Object.fromEntries(location.searchParams);
      expect(params).toMatchObject({
        response_type: 'code',
        client_id: 'test-client-id',
        redirect_uri: 'http://localhost:3000/api/auth/callback',
        scope: 'openid email profile',
        code_challenge_method: 'S256',
        hd: 'example.test',
      });
      expect(params['code_challenge']).toMatch(/^[\w-]{43}$/);
      expect(params['state']).toMatch(/^[\w-]{20,}$/);
      expect(params['nonce']).toMatch(/^[\w-]{20,}$/);
      const transaction = cookieNamed(login, '__Host-bosco_oidc=') ?? '';
      expect(transaction).toMatch(/HttpOnly/);
      expect(transaction).toMatch(/Secure/);
      expect(transaction).toMatch(/SameSite=Lax/);
      expect(transaction).toMatch(/Path=\//);
      expect(params['prompt']).toBeUndefined();
    },
  );

  viaStubIssuer(
    'silent mode asks for no prompt, with the same PKCE, state, nonce and hint',
    async () => {
      const login = await api(app).get('/api/auth/login?silent=1');

      expect(login.status).toBe(302);
      const params = Object.fromEntries(new URL(login.headers['location'] as string).searchParams);
      expect(params).toMatchObject({
        prompt: 'none',
        code_challenge_method: 'S256',
        hd: 'example.test',
        redirect_uri: 'http://localhost:3000/api/auth/callback',
      });
      expect(params['code_challenge']).toMatch(/^[\w-]{43}$/);
      expect(params['state']).toMatch(/^[\w-]{20,}$/);
      expect(params['nonce']).toMatch(/^[\w-]{20,}$/);
      expect(cookieNamed(login, '__Host-bosco_oidc=')).toMatch(/HttpOnly/);
    },
  );

  viaStubIssuer.each(['0', 'true', ''])('ignores silent=%s: a normal sign-in', async (value) => {
    const login = await api(app).get(`/api/auth/login?silent=${value}`);

    const location = new URL(login.headers['location'] as string);
    expect(location.searchParams.get('prompt')).toBeNull();
  });
});

describe('GET /api/auth/callback', () => {
  viaStubIssuer(
    'sends a first sign-in back to try again while people writes hold the lock',
    async () => {
      const release = await holdPeopleLock(url);
      try {
        const { callback } = await signIn(identity());
        // auth_error=failed: the web app says "Sign-in failed. Please try again."
        expect(callback.status).toBe(302);
        expect(callback.headers['location']).toBe(FAILED);
        expect(cookieNamed(callback, '__Host-bosco_session=')).toBeUndefined();
      } finally {
        await release();
      }
      const { callback } = await signIn(identity());
      expect(callback.headers['location']).toBe(WEB_APP);
    },
  );

  viaStubIssuer(
    'signs a company manager in: account, session cookie, back to the web app',
    async () => {
      const { callback } = await signIn(identity());

      expect(callback.status).toBe(302);
      expect(callback.headers['location']).toBe(WEB_APP);
      const cookie = cookieNamed(callback, '__Host-bosco_session=') ?? '';
      expect(cookie).toMatch(/HttpOnly/);
      expect(cookie).toMatch(/Secure/);
      expect(cookie).toMatch(/SameSite=Lax/);
      expect(cookie).toMatch(/Path=\//);
      expect(cookie).toMatch(/Max-Age=3600/);
      // The one-time transaction cookie is cleared.
      expect(cookieNamed(callback, '__Host-bosco_oidc=')).toMatch(/Expires=Thu, 01 Jan 1970/);
      const accounts = await db.select().from(account);
      expect(accounts).toEqual([
        expect.objectContaining({
          oidcSubject: 'google-subject-1',
          email: 'manager.one@example.test',
          displayName: 'Manager One',
        }),
      ]);
      expect(await db.select().from(session)).toHaveLength(1);
    },
  );

  viaStubIssuer('falls back to the email when the token has no name', async () => {
    await signIn(identity({ name: undefined }));

    const [row] = await db.select().from(account);
    expect(row?.displayName).toBe('manager.one@example.test');
  });

  viaStubIssuer.each([
    ['a bidi override', 'Manager\u202eenO'],
    ['a zero-width space', 'Manager\u200bOne'],
    ['a line break', 'Manager\nOne'],
    ['blanks only', '   '],
    ['no letter or number', '\u200d-\u200d'],
    ['more than 200 characters', 'M'.repeat(201)],
  ])('falls back to the email when the name holds %s (people name rule)', async (_case, name) => {
    const { callback } = await signIn(identity({ name }));

    expect(callback.headers['location']).toBe(WEB_APP);
    const [row] = await db.select().from(account);
    expect(row?.displayName).toBe('manager.one@example.test');
  });

  viaStubIssuer('keeps a name the people rule accepts, trimmed, joiners included', async () => {
    await signIn(identity({ name: '  Manager\u200dOne  ' }));

    const [row] = await db.select().from(account);
    expect(row?.displayName).toBe('Manager\u200dOne');
  });

  viaStubIssuer('accepts the domain whatever its case in the token', async () => {
    const { callback } = await signIn(identity({ hd: 'Example.TEST' }));

    expect(callback.headers['location']).toBe(WEB_APP);
  });

  viaStubIssuer.each<[string, JWTPayload]>([
    ['another Workspace domain', { hd: 'other.test' }],
    ['a consumer account (no hd), even with a company-looking email', { hd: undefined }],
    ['a company email suffix with another hd', { hd: 'evil.test' }],
    ['an unverified email', { email_verified: false }],
    ['an email_verified given as a string', { email_verified: 'true' }],
    ['a missing email', { email: undefined }],
  ])('refuses %s: no account, no session', async (_case, overrides) => {
    const { callback } = await signIn(identity(overrides));

    expect(callback.status).toBe(302);
    expect(callback.headers['location']).toBe(DENIED);
    expect(sessionCookie(callback)).toBe('');
    expect(await db.select().from(account)).toEqual([]);
    expect(await db.select().from(session)).toEqual([]);
  });

  viaStubIssuer(
    'refuses an email held by another subject with the same non-revealing code',
    async () => {
      await upsertAccountFromOidc(db, {
        subject: 'google-subject-2',
        email: 'Manager.One@example.test',
        displayName: 'Earlier holder',
      });

      const { callback } = await signIn(identity());

      expect(callback.headers['location']).toBe(DENIED);
      expect(sessionCookie(callback)).toBe('');
      expect(await db.select().from(account)).toHaveLength(1);
      expect(await db.select().from(session)).toEqual([]);
    },
  );

  viaStubIssuer.each<[string, Omit<StubGrant, 'claims'> & { nonce?: string; state?: string }]>([
    ['a token signed by an unknown key', { foreignKey: true }],
    ['a token for another client', { audience: 'another-client' }],
    ['an expired token', { expiresIn: -120 }],
    ['a replayed or foreign nonce', { nonce: 'not-the-nonce-we-sent' }],
    ['a state that does not match', { state: 'not-the-state-we-sent' }],
  ])('fails on %s: no account, no session', async (_case, options) => {
    const { callback } = await signIn(identity(), options);

    expect(callback.headers['location']).toBe(FAILED);
    expect(sessionCookie(callback)).toBe('');
    expect(await db.select().from(account)).toEqual([]);
  });

  inProcessOnly(
    'fails, logging no driver message, when the database refuses the account',
    async () => {
      // A NUL byte is valid JSON but Postgres refuses it in text: a real database error. In the
      // subject, since a name holding one now falls back to the email.
      const warn = vi.spyOn(Logger.prototype, 'warn');
      const error = vi.spyOn(Logger.prototype, 'error');
      try {
        const { callback } = await signIn(identity({ sub: 'google-subject\u00001' }));

        expect(callback.headers['location']).toBe(FAILED);
        expect(sessionCookie(callback)).toBe('');
        expect(await db.select().from(account)).toEqual([]);
        const logged = JSON.stringify([...warn.mock.calls, ...error.mock.calls]);
        expect(logged).toContain('Sign-in failed');
        expect(logged).not.toContain('manager.one@example.test');
      } finally {
        warn.mockRestore();
        error.mockRestore();
      }
    },
  );

  it('fails without the transaction cookie (callback not started here)', async () => {
    const callback = await api(app).get('/api/auth/callback?code=whatever&state=whatever');

    expect(callback.headers['location']).toBe(FAILED);
  });

  it.each(['not-base64-json', Buffer.from('{"state":1}').toString('base64url')])(
    'fails on a tampered transaction cookie %s',
    async (value) => {
      const callback = await api(app)
        .get('/api/auth/callback?code=whatever&state=whatever')
        .set('Cookie', `__Host-bosco_oidc=${value}`);

      expect(callback.headers['location']).toBe(FAILED);
    },
  );

  // Builds a second in-process app, with an unreachable issuer.
  it.skipIf(blackBox)(
    'sends the browser back with failed when the issuer is unreachable',
    async () => {
      // A closed port: discovery fails at login and again at callback (never cached).
      const unreachable = await createApp({ oidcIssuer: 'http://127.0.0.1:9' });
      try {
        const login = await api(unreachable).get('/api/auth/login');
        expect(login.headers['location']).toBe(FAILED);
        const transaction = Buffer.from(
          JSON.stringify({ state: 's', nonce: 'n', codeVerifier: 'v' }),
        ).toString('base64url');
        const callback = await api(unreachable)
          .get('/api/auth/callback?code=c&state=s')
          .set('Cookie', `__Host-bosco_oidc=${transaction}`);
        expect(callback.headers['location']).toBe(FAILED);
      } finally {
        await unreachable.close();
      }
    },
  );

  viaStubIssuer('fails when the issuer reports an error instead of a code', async () => {
    const login = await api(app).get('/api/auth/login');
    const state = new URL(login.headers['location'] as string).searchParams.get('state');
    const transaction = cookieNamed(login, '__Host-bosco_oidc=')?.split(';')[0] ?? '';

    const callback = await api(app)
      .get(`/api/auth/callback?error=access_denied&state=${state}`)
      .set('Cookie', transaction);

    expect(callback.headers['location']).toBe(FAILED);
  });

  /** Starts a login and answers its callback with an issuer error, as Google does. */
  async function callbackWithError(error: string, options: { login?: string; state?: string }) {
    const login = await api(app).get(options.login ?? '/api/auth/login');
    const state =
      options.state ?? new URL(login.headers['location'] as string).searchParams.get('state');
    const transaction = cookieNamed(login, '__Host-bosco_oidc=')?.split(';')[0] ?? '';
    return api(app)
      .get(`/api/auth/callback?error=${error}&state=${state ?? ''}`)
      .set('Cookie', transaction);
  }

  viaStubIssuer.each([
    'login_required',
    'interaction_required',
    'consent_required',
    'account_selection_required',
  ])('a silent sign-in answered %s lands signed out, with no error', async (error) => {
    const callback = await callbackWithError(error, { login: '/api/auth/login?silent=1' });

    expect(callback.status).toBe(302);
    expect(callback.headers['location']).toBe(WEB_APP);
    expect(cookieNamed(callback, '__Host-bosco_session=')).toBeUndefined();
    expect(cookieNamed(callback, '__Host-bosco_oidc=')).toMatch(/Expires=Thu, 01 Jan 1970/);
    expect(await db.select().from(session)).toHaveLength(0);
  });

  viaStubIssuer('refuses a silent-sign-in error whose state does not match (CSRF)', async () => {
    const callback = await callbackWithError('login_required', {
      login: '/api/auth/login?silent=1',
      state: 'forged-state',
    });

    expect(callback.headers['location']).toBe(FAILED);
  });

  it('refuses a silent-sign-in error without the transaction cookie', async () => {
    const callback = await api(app).get('/api/auth/callback?error=login_required&state=whatever');

    expect(callback.headers['location']).toBe(FAILED);
  });

  viaStubIssuer('keeps failed for login_required after a normal (not silent) sign-in', async () => {
    const callback = await callbackWithError('login_required', {});

    expect(callback.headers['location']).toBe(FAILED);
  });

  viaStubIssuer('keeps failed for any other issuer error after a silent sign-in', async () => {
    const callback = await callbackWithError('access_denied', {
      login: '/api/auth/login?silent=1',
    });

    expect(callback.headers['location']).toBe(FAILED);
  });

  viaStubIssuer(
    'a silent sign-in of an account no longer in the domain lands signed out',
    async () => {
      const { callback } = await signIn(identity({ hd: 'elsewhere.test' }), {
        login: '/api/auth/login?silent=1',
      });

      expect(callback.headers['location']).toBe(WEB_APP);
      expect(cookieNamed(callback, '__Host-bosco_session=')).toBeUndefined();
      expect(await db.select().from(session)).toHaveLength(0);
    },
  );

  viaStubIssuer('a silent sign-in of a company manager signs them in', async () => {
    const { callback } = await signIn(identity(), { login: '/api/auth/login?silent=1' });

    expect(callback.headers['location']).toBe(WEB_APP);
    expect(sessionCookie(callback)).not.toBe('');
  });

  viaStubIssuer(
    'ends the session the browser already had when someone signs in again',
    async () => {
      const first = await signIn(identity());

      const second = await signIn(identity({ sub: 'google-subject-4', email: 'b@example.test' }), {
        cookie: sessionCookie(first.callback),
      });

      expect(second.callback.headers['location']).toBe(WEB_APP);
      expect(await db.select().from(session)).toHaveLength(1);
      const me = await api(app).get('/api/auth/me').set('Cookie', sessionCookie(first.callback));
      expect(me.status).toBe(401);
    },
  );

  inProcessOnly('fails, opening no session, when ending the previous session fails', async () => {
    const first = await signIn(identity());
    const logout = vi
      .spyOn(AuthService.prototype, 'logout')
      .mockRejectedValueOnce(new Error('connection lost'));
    try {
      const second = await signIn(identity(), { cookie: sessionCookie(first.callback) });

      expect(second.callback.headers['location']).toBe(FAILED);
      expect(sessionCookie(second.callback)).toBe('');
      expect(await db.select().from(session)).toHaveLength(1);
      const me = await api(app).get('/api/auth/me').set('Cookie', sessionCookie(first.callback));
      expect(me.status).toBe(200);
    } finally {
      logout.mockRestore();
    }
  });

  viaStubIssuer('purges expired sessions at login', async () => {
    const holder = await upsertAccountFromOidc(db, {
      subject: 'google-subject-3',
      email: 'manager.three@example.test',
      displayName: 'Manager Three',
    });
    const hour = 3_600_000;
    await db.insert(session).values({
      tokenHash: 'a'.repeat(64),
      accountId: holder.id,
      createdAt: new Date(Date.now() - 2 * hour),
      expiresAt: new Date(Date.now() - hour),
    });

    // A session from before the 1-hour lifetime: still within its stored 7-day expiry.
    await db.insert(session).values({
      tokenHash: 'b'.repeat(64),
      accountId: holder.id,
      createdAt: new Date(Date.now() - 2 * hour),
      expiresAt: new Date(Date.now() + 5 * 24 * hour),
    });

    await signIn(identity());

    const rows = await db.select().from(session);
    expect(rows).toHaveLength(1);
    expect(rows[0]?.tokenHash).not.toBe('a'.repeat(64));
    expect(rows[0]?.tokenHash).not.toBe('b'.repeat(64));
  });
});

describe('GET /api/auth/me', () => {
  viaStubIssuer('returns the signed-in account', async () => {
    const { callback } = await signIn(identity());
    const [row] = await db.select().from(account);

    const me = await api(app).get('/api/auth/me').set('Cookie', sessionCookie(callback));

    expect(me.status).toBe(200);
    expect(me.body).toEqual({
      id: row?.id,
      email: 'manager.one@example.test',
      displayName: 'Manager One',
      mode: 'google',
      personId: row?.personId,
    });
    expect(row?.personId).toEqual(expect.any(String));
  });

  viaStubIssuer('answers a null personId for an account linked to no person', async () => {
    const { callback } = await signIn(identity());
    await db.update(account).set({ personId: null });

    const me = await api(app).get('/api/auth/me').set('Cookie', sessionCookie(callback));

    expect(me.status).toBe(200);
    expect(me.body).toMatchObject({ personId: null });
  });

  viaStubIssuer.each([
    ['a session created 2 hours ago, from before the 1-hour lifetime (7-day expiry)', 2, 401],
    ['a session created 30 minutes ago with a 7-day expiry', 0.5, 200],
  ])('answers for %s', async (_case, ageHours, status) => {
    const { callback } = await signIn(identity());
    const hour = 3_600_000;
    await db.update(session).set({
      createdAt: new Date(Date.now() - ageHours * hour),
      expiresAt: new Date(Date.now() + 5 * 24 * hour),
    });

    const me = await api(app).get('/api/auth/me').set('Cookie', sessionCookie(callback));

    expect(me.status).toBe(status);
  });

  it.each([
    ['no cookie', ''],
    ['an unknown token', '__Host-bosco_session=not-a-session'],
    ['a malformed cookie', '__Host-bosco_session=%E0%A4%A'],
  ])('answers 401 with %s', async (_case, cookie) => {
    const me = await api(app).get('/api/auth/me').set('Cookie', cookie);

    expect(me.status).toBe(401);
  });
});

describe('POST /api/auth/logout', () => {
  viaStubIssuer('deletes the session and clears the cookie', async () => {
    const { callback } = await signIn(identity());
    const cookie = sessionCookie(callback);

    const logout = await api(app)
      .post('/api/auth/logout')
      .set('Origin', ORIGIN)
      .set('Cookie', cookie);

    expect(logout.status).toBe(204);
    expect(cookieNamed(logout, '__Host-bosco_session=')).toMatch(/Expires=Thu, 01 Jan 1970/);
    expect(await db.select().from(session)).toEqual([]);
    const me = await api(app).get('/api/auth/me').set('Cookie', cookie);
    expect(me.status).toBe(401);
  });

  viaStubIssuer.each([
    ['no Origin header', undefined],
    ['a cross-site Origin', 'https://evil.example'],
    ['an opaque Origin', 'null'],
  ])('refuses %s with 403 and keeps the session (CSRF)', async (_case, origin) => {
    const { callback } = await signIn(identity());
    const call = api(app).post('/api/auth/logout').set('Cookie', sessionCookie(callback));

    const logout = await (origin === undefined ? call : call.set('Origin', origin));

    expect(logout.status).toBe(403);
    expect(await db.select().from(session)).toHaveLength(1);
  });

  it('answers 204 without a session', async () => {
    const logout = await api(app).post('/api/auth/logout').set('Origin', ORIGIN);

    expect(logout.status).toBe(204);
  });
});

describe('POST /api/auth/logout-everywhere', () => {
  async function logoutEverywhere(cookie: string, origin: string | undefined) {
    const call = api(app).post('/api/auth/logout-everywhere').set('Cookie', cookie);
    return origin === undefined ? call : call.set('Origin', origin);
  }

  viaStubIssuer('ends every session of the manager, on every device, and only theirs', async () => {
    const laptop = sessionCookie((await signIn(identity())).callback);
    const phone = sessionCookie((await signIn(identity())).callback);
    const otherManager = identity({ sub: 'google-subject-2', email: 'manager.two@example.test' });
    const other = sessionCookie((await signIn(otherManager)).callback);

    const logout = await logoutEverywhere(laptop, ORIGIN);

    expect(logout.status).toBe(204);
    expect(cookieNamed(logout, '__Host-bosco_session=')).toMatch(/Expires=Thu, 01 Jan 1970/);
    for (const [cookie, status] of [
      [laptop, 401],
      [phone, 401],
      [other, 200],
    ] as const) {
      const me = await api(app).get('/api/auth/me').set('Cookie', cookie);
      expect(me.status).toBe(status);
    }
    expect(await db.select().from(session)).toHaveLength(1);
  });

  viaStubIssuer.each([
    ['no Origin header', undefined],
    ['a cross-site Origin', 'https://evil.example'],
    ['an opaque Origin', 'null'],
  ])('refuses %s with 403 and keeps the sessions (CSRF)', async (_case, origin) => {
    const laptop = sessionCookie((await signIn(identity())).callback);
    await signIn(identity());

    const logout = await logoutEverywhere(laptop, origin);

    expect(logout.status).toBe(403);
    expect(await db.select().from(session)).toHaveLength(2);
  });

  viaStubIssuer.each([
    ['no cookie', ''],
    ['an unknown token', '__Host-bosco_session=not-a-session'],
  ])('answers 401 with %s and ends nothing', async (_case, cookie) => {
    await signIn(identity());

    const logout = await logoutEverywhere(cookie, ORIGIN);

    expect(logout.status).toBe(401);
    expect(await db.select().from(session)).toHaveLength(1);
  });
});
