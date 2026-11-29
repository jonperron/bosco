import {
  CanActivate,
  ExecutionContext,
  ForbiddenException,
  Inject,
  HttpException,
  Injectable,
  UnauthorizedException,
} from '@nestjs/common';

import type { Account } from '@bosco/db';
import type { Request, Response } from 'express';

import { AuthService } from './auth.service.js';
import { WriteLimiter } from './write-limit.js';

// __Host-: Secure, path /, no Domain, so a sibling subdomain cannot plant or overwrite them.
export const SESSION_COOKIE = '__Host-bosco_session';
export const TRANSACTION_COOKIE = '__Host-bosco_oidc';

/** OpenAPI: the Retry-After header of a 429 or 503 answer. */
export const RETRY_AFTER_HEADER = {
  'Retry-After': { description: 'Seconds to wait before retrying.', schema: { type: 'integer' } },
};

/** OpenAPI: the 429 that limitWrites answers on any write behind this guard. */
export const TOO_MANY_WRITES = {
  description: 'Too many writes from your account; retry after Retry-After seconds.',
  headers: RETRY_AFTER_HEADER,
};

export interface AuthenticatedRequest extends Request {
  account: Account;
}

/** The value of one cookie of the request, or null if absent or malformed. */
export function readCookie(request: Request, name: string): string | null {
  for (const part of (request.headers.cookie ?? '').split(';')) {
    const separator = part.indexOf('=');
    if (separator !== -1 && part.slice(0, separator).trim() === name) {
      try {
        return decodeURIComponent(part.slice(separator + 1).trim());
      } catch {
        return null;
      }
    }
  }
  return null;
}

const LOOPBACK_NAMES = new Set(['127.0.0.1', 'localhost', '[::1]']);

function isLoopbackHost(host: string | undefined): boolean {
  if (host === undefined) return false;
  try {
    return LOOPBACK_NAMES.has(new URL(`http://${host}`).hostname);
  } catch {
    return false;
  }
}

const SAFE_METHODS = new Set(['GET', 'HEAD', 'OPTIONS']);
const PROXY_HEADERS = ['x-forwarded-for', 'forwarded', 'via'];

/**
 * CSRF: browsers send Origin on every write (POST, PUT, PATCH, DELETE); only the app's own origin
 * may write. Shared by SessionGuard and logout. Reads stay open: they change nothing.
 */
export function assertOwnOriginOnWrite(request: Request, ownOrigin: string): void {
  if (!SAFE_METHODS.has(request.method) && request.headers.origin !== ownOrigin) {
    throw new ForbiddenException();
  }
}

/**
 * Loopback is not enough in local mode: the manager's browser runs every website's scripts. A
 * rebound DNS name shows in Host, a cross-site request in Origin (or, for an image or a link that
 * sends none, in Sec-Fetch-Site); only the app's own origin (the Host it was reached on), or a
 * client that sends no Origin (curl, a local script), may act as the manager. Another loopback
 * port is another origin: it is same-site, so it would pass a Sec-Fetch-Site check alone. A proxy
 * header means the request did not come from this machine's browser directly: refused.
 */
function isOwnLoopbackRequest(request: Request): boolean {
  const { host, origin } = request.headers;
  return (
    isLoopbackHost(host) &&
    request.headers['sec-fetch-site'] !== 'cross-site' &&
    (origin === undefined || origin === `http://${host}`) &&
    !PROXY_HEADERS.some((name) => name in request.headers)
  );
}

/**
 * Resolves the session cookie to its account (`request.account`); 401 otherwise, 403 for a write
 * from another origin. In local mode every request from the app's own loopback origin is the
 * local manager's (403 otherwise): no cookie is read, and the API only listens on loopback.
 */
@Injectable()
export class SessionGuard implements CanActivate {
  constructor(
    @Inject(AuthService) private readonly auth: AuthService,
    @Inject(WriteLimiter) private readonly writeLimiter: WriteLimiter,
  ) {}

  async canActivate(context: ExecutionContext): Promise<boolean> {
    const request = context.switchToHttp().getRequest<AuthenticatedRequest>();
    if (this.auth.mode === 'local') {
      if (!isOwnLoopbackRequest(request)) throw new ForbiddenException();
      request.account = await this.auth.localAccount();
      this.limitWrites(context, request);
      return true;
    }
    assertOwnOriginOnWrite(request, this.auth.googleSetting('PUBLIC_URL'));
    const token = readCookie(request, SESSION_COOKIE);
    const account = token === null ? null : await this.auth.findAccount(token);
    if (account === null) throw new UnauthorizedException();
    request.account = account;
    this.limitWrites(context, request);
    return true;
  }

  /** 429 with Retry-After once an account sends too many writes; reads are never counted. */
  private limitWrites(context: ExecutionContext, request: AuthenticatedRequest): void {
    if (SAFE_METHODS.has(request.method)) return;
    const retryAfter = this.writeLimiter.hit(request.account.id);
    if (retryAfter === null) return;
    context.switchToHttp().getResponse<Response>().setHeader('Retry-After', String(retryAfter));
    throw new HttpException('Too many writes; retry after Retry-After seconds', 429);
  }
}
