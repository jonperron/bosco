import { Inject, Injectable, Logger } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import * as oidc from 'openid-client';

import {
  AccountEmailConflictError,
  createSession,
  deleteAccountSessions,
  deleteExpiredSessions,
  deleteSession,
  findSession,
  upsertAccountFromOidc,
  type Account,
  type Database,
} from '@bosco/db';

import type { Env, GoogleKey } from '../config/env.js';
import { DATABASE } from '../database/database.module.js';
import { toDisplayName } from '../people/display-name.js';

/** Injection token of the OIDC issuer; Google in production, a local stub in tests. */
export const OIDC_ISSUER = Symbol('OIDC_ISSUER');
export const GOOGLE_ISSUER = 'https://accounts.google.com';

/**
 * Fixed on purpose (no knob): a session lasts one hour, so a manager who leaves the company (account
 * suspended, or out of the domain) loses access within the hour. The web app then signs the manager
 * back in silently (`prompt=none`) while their Google account stays valid.
 */
export const SESSION_LIFETIME_SECONDS = 60 * 60;
/** Time allowed between the redirect to Google and the callback. */
export const LOGIN_TRANSACTION_SECONDS = 10 * 60;

/** `local`: one implicit manager, no sign-in (the default); `google`: Google Workspace sign-in. */
export type AuthMode = 'local' | 'google';

/**
 * The only manager of local mode; fixed on purpose (no knob). The subject cannot be a Google one
 * (those are numeric) and the email cannot pass the company-domain check, so Google sign-in never
 * reaches this account.
 */
export const LOCAL_MANAGER = {
  subject: 'local',
  email: 'manager@localhost',
  displayName: 'Local manager',
} as const;

/** One-time secrets of a login in progress, kept in a short-lived cookie until the callback. */
export interface LoginTransaction {
  readonly state: string;
  readonly nonce: string;
  readonly codeVerifier: string;
  /** Started with `prompt=none`: the web app re-signing a manager in after their session expired. */
  readonly silent: boolean;
}

/**
 * `denied`: not allowed to sign in; `failed`: the exchange went wrong, try again; `signedOut`: a
 * silent sign-in found no usable Google session or account, so the manager simply lands signed out.
 */
export type LoginRefusal = 'denied' | 'failed' | 'signedOut';

/** Google's answers to `prompt=none` that only mean "the manager must act": not a failure. */
const SILENT_SIGN_IN_ERRORS: ReadonlySet<string> = new Set([
  'login_required',
  'interaction_required',
  'consent_required',
  'account_selection_required',
]);

export type LoginOutcome =
  | { readonly ok: true; readonly token: string }
  | { readonly ok: false; readonly reason: LoginRefusal };

/** Name and code of an error, never its message: OIDC errors may quote tokens or claims. */
function describe(error: unknown): string {
  if (!(error instanceof Error)) return typeof error;
  const code = (error as { code?: unknown }).code;
  return typeof code === 'string' ? `${error.name} ${code}` : error.name;
}

@Injectable()
export class AuthService {
  private readonly logger = new Logger(AuthService.name);
  private configuration: Promise<oidc.Configuration> | null = null;
  private local: Promise<Account> | null = null;

  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(OIDC_ISSUER) private readonly issuer: string,
    @Inject(ConfigService) private readonly config: ConfigService<Env, true>,
  ) {}

  get mode(): AuthMode {
    return this.config.get('GOOGLE_AUTH_ENABLED', { infer: true }) ? 'google' : 'local';
  }

  /** A Google setting; validateEnv guarantees it is set whenever the mode is google. */
  googleSetting(key: GoogleKey): string {
    const value = this.config.get(key, { infer: true });
    if (value === null) throw new Error(`${key} is not set: Google sign-in is off`);
    return value;
  }

  get redirectUri(): string {
    return `${this.googleSetting('PUBLIC_URL')}/api/auth/callback`;
  }

  /** Local mode's manager: created at startup if missing (idempotent), then cached. */
  localAccount(): Promise<Account> {
    this.local ??= upsertAccountFromOidc(this.db, LOCAL_MANAGER).catch((error: unknown) => {
      this.local = null;
      throw error;
    });
    return this.local;
  }

  /** The URL to send the browser to, and the secrets to keep until the callback. */
  async startLogin(silent = false): Promise<{ url: string; transaction: LoginTransaction } | null> {
    const configuration = await this.discover();
    if (configuration === null) return null;
    const transaction = {
      state: oidc.randomState(),
      nonce: oidc.randomNonce(),
      codeVerifier: oidc.randomPKCECodeVerifier(),
      silent,
    };
    const url = oidc.buildAuthorizationUrl(configuration, {
      redirect_uri: this.redirectUri,
      scope: 'openid email profile',
      code_challenge: await oidc.calculatePKCECodeChallenge(transaction.codeVerifier),
      code_challenge_method: 'S256',
      state: transaction.state,
      nonce: transaction.nonce,
      // A hint for Google's account chooser only; the hd claim is what is enforced.
      hd: this.googleSetting('GOOGLE_WORKSPACE_DOMAIN'),
      ...(silent ? { prompt: 'none' } : {}),
    });
    return { url: url.href, transaction };
  }

  /**
   * Exchanges the code, checks the ID token (signature, issuer, audience, expiry, nonce) and the
   * company domain, then ends the browser's previous session (if any) and opens a new one. A
   * refusal opens no session; a failure opens none either, issues no token, and may leave the
   * previous session ended (signed out, never a session nobody holds).
   */
  async finishLogin(
    callbackUrl: URL,
    transaction: LoginTransaction,
    previousToken: string | null,
  ): Promise<LoginOutcome> {
    const configuration = await this.discover();
    if (configuration === null) return { ok: false, reason: 'failed' };
    let claims: oidc.IDToken | undefined;
    try {
      const tokens = await oidc.authorizationCodeGrant(
        configuration,
        callbackUrl,
        {
          pkceCodeVerifier: transaction.codeVerifier,
          expectedState: transaction.state,
          expectedNonce: transaction.nonce,
          idTokenExpected: true,
        },
        // The registered URI, not one rebuilt from the request path (case, trailing slash).
        { redirect_uri: this.redirectUri },
      );
      claims = tokens.claims();
    } catch (error) {
      // Thrown only once the state matched (checked first), so a forged callback cannot use it.
      if (
        transaction.silent &&
        error instanceof oidc.AuthorizationResponseError &&
        SILENT_SIGN_IN_ERRORS.has(error.error)
      ) {
        return { ok: false, reason: 'signedOut' };
      }
      this.logger.warn(`Sign-in failed: ${describe(error)}`);
      return { ok: false, reason: 'failed' };
    }
    const domain = this.googleSetting('GOOGLE_WORKSPACE_DOMAIN');
    // The email suffix proves nothing: only Google's hd claim says the account is the company's.
    if (
      claims === undefined ||
      claims.email_verified !== true ||
      typeof claims.email !== 'string' ||
      typeof claims.hd !== 'string' ||
      claims.hd.toLowerCase() !== domain
    ) {
      this.logger.log('Sign-in denied: not a verified account of the company domain');
      return { ok: false, reason: transaction.silent ? 'signedOut' : 'denied' };
    }
    // A missing name, or one the people routes would refuse, falls back to the email.
    const displayName = toDisplayName(claims['name']) ?? claims.email;
    try {
      const account = await upsertAccountFromOidc(this.db, {
        subject: claims.sub,
        email: claims.email,
        displayName,
      });
      // Opportunistic purge: logins are rare enough, and no scheduler exists yet.
      await deleteExpiredSessions(this.db, SESSION_LIFETIME_SECONDS);
      // Before the new session, so a failure here leaves no live session nobody holds a token for.
      // A new sign-in in this browser ends the session it replaces, so a copied cookie dies too.
      if (previousToken !== null) await this.logout(previousToken);
      const { token } = await createSession(this.db, account.id, SESSION_LIFETIME_SECONDS);
      return { ok: true, token };
    } catch (error) {
      if (error instanceof AccountEmailConflictError) {
        // The message names the case (email or person already taken) and never the email.
        this.logger.log(`Sign-in denied: ${error.message}`);
        return { ok: false, reason: transaction.silent ? 'signedOut' : 'denied' };
      }
      // describe() only: a driver message can quote the email or other claims.
      this.logger.warn(`Sign-in failed: ${describe(error)}`);
      return { ok: false, reason: 'failed' };
    }
  }

  async findAccount(token: string): Promise<Account | null> {
    // The age limit also ends the sessions opened before the lifetime went from 7 days to 1 hour.
    return (await findSession(this.db, token, SESSION_LIFETIME_SECONDS))?.account ?? null;
  }

  async logout(token: string): Promise<void> {
    await deleteSession(this.db, token);
  }

  /** Ends every session of the account, on every device. */
  async logoutEverywhere(accountId: string): Promise<void> {
    await deleteAccountSessions(this.db, accountId);
  }

  /** Discovery is cached once it succeeds; a failure is retried at the next login. */
  private async discover(): Promise<oidc.Configuration | null> {
    this.configuration ??= this.runDiscovery();
    try {
      return await this.configuration;
    } catch (error) {
      this.configuration = null;
      this.logger.error(`OIDC discovery failed: ${describe(error)}`);
      return null;
    }
  }

  private async runDiscovery(): Promise<oidc.Configuration> {
    const issuer = new URL(this.issuer);
    const configuration = await oidc.discovery(
      issuer,
      this.googleSetting('GOOGLE_CLIENT_ID'),
      this.googleSetting('GOOGLE_CLIENT_SECRET'),
      undefined,
      // Plain HTTP is only reachable through the test-only stub issuer; Google is https.
      issuer.protocol === 'http:' ? { execute: [oidc.allowInsecureRequests] } : undefined,
    );
    // Verify the ID token signature against the issuer's JWKS, not only TLS to its endpoint.
    oidc.enableNonRepudiationChecks(configuration);
    return configuration;
  }
}
