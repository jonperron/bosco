import { HttpException, Logger, type ExecutionContext } from '@nestjs/common';
import { describe, expect, it, vi } from 'vitest';

import type { AuthService } from '@/auth/auth.service.js';
import { SessionGuard } from '@/auth/session.guard.js';
import { WRITE_LIMIT, WRITE_WINDOW_MS, WriteLimiter } from '@/auth/write-limit.js';

const PUBLIC_URL = 'https://bosco.example.test';

describe('WriteLimiter', () => {
  it('allows WRITE_LIMIT writes in a window, then answers the seconds left', () => {
    const limiter = new WriteLimiter();
    for (let write = 0; write < WRITE_LIMIT; write++) {
      expect(limiter.hit('account-1', 1_000)).toBeNull();
    }
    expect(limiter.hit('account-1', 1_000 + 10_500)).toBe(50);
  });

  it('counts each account on its own', () => {
    const limiter = new WriteLimiter();
    for (let write = 0; write <= WRITE_LIMIT; write++) limiter.hit('account-1', 0);
    expect(limiter.hit('account-1', 0)).not.toBeNull();
    expect(limiter.hit('account-2', 0)).toBeNull();
  });

  it('starts a fresh window once the previous one has passed', () => {
    const limiter = new WriteLimiter();
    for (let write = 0; write <= WRITE_LIMIT; write++) limiter.hit('account-1', 0);
    expect(limiter.hit('account-1', WRITE_WINDOW_MS - 1)).toBe(1);
    expect(limiter.hit('account-1', WRITE_WINDOW_MS)).toBeNull();
  });

  it('logs the first refusal of a window only, naming the account id', () => {
    const warn = vi.spyOn(Logger.prototype, 'warn').mockImplementation(() => undefined);
    try {
      const limiter = new WriteLimiter();
      for (let write = 0; write < WRITE_LIMIT + 5; write++) limiter.hit('account-1', 0);
      expect(warn.mock.calls).toEqual([['Write limit reached by account account-1']]);
    } finally {
      warn.mockRestore();
    }
  });

  it('forgets accounts idle for a whole window, so memory stays bounded', () => {
    const limiter = new WriteLimiter();
    for (let account = 0; account < 1_000; account++) limiter.hit(`account-${account}`, 0);
    expect(limiter.size).toBe(1_000);
    limiter.hit('account-active', WRITE_WINDOW_MS);
    expect(limiter.size).toBe(1);
  });
});

/** Google mode with a valid session cookie and a write from the app's own origin. */
function guard(limiter: WriteLimiter, accountId = 'account-1'): SessionGuard {
  const auth = {
    mode: 'google',
    googleSetting: () => PUBLIC_URL,
    findAccount: () => Promise.resolve({ id: accountId }),
  };
  return new SessionGuard(auth as unknown as AuthService, limiter);
}

function context(method: string) {
  const headers: Record<string, string> = {
    cookie: '__Host-bosco_session=token',
    origin: PUBLIC_URL,
  };
  const responseHeaders: Record<string, string> = {};
  const response = {
    setHeader: (name: string, value: string) => (responseHeaders[name] = value),
  };
  const request = { method, headers };
  const executionContext = {
    switchToHttp: () => ({ getRequest: () => request, getResponse: () => response }),
  } as unknown as ExecutionContext;
  return { executionContext, responseHeaders };
}

describe('SessionGuard write limit', () => {
  it('answers 429 with Retry-After once an account passes the limit', async () => {
    const limiter = new WriteLimiter();
    const hit = vi.spyOn(limiter, 'hit');
    for (let write = 0; write < WRITE_LIMIT; write++) {
      await expect(guard(limiter).canActivate(context('POST').executionContext)).resolves.toBe(
        true,
      );
    }
    const { executionContext, responseHeaders } = context('DELETE');
    const refusal = await guard(limiter)
      .canActivate(executionContext)
      .catch((error: unknown) => error);
    expect(refusal).toBeInstanceOf(HttpException);
    expect((refusal as HttpException).getStatus()).toBe(429);
    // The header is the limiter's own answer, whole seconds within one window.
    const retryAfter = hit.mock.results.at(-1)?.value as number;
    expect(responseHeaders['Retry-After']).toBe(String(retryAfter));
    expect(retryAfter).toBeGreaterThan(0);
    expect(retryAfter).toBeLessThanOrEqual(WRITE_WINDOW_MS / 1000);
    // Another account is not held back by the first one's flood.
    await expect(
      guard(limiter, 'account-2').canActivate(context('PATCH').executionContext),
    ).resolves.toBe(true);
  });

  it('never limits reads', async () => {
    const limiter = new WriteLimiter();
    for (let read = 0; read < WRITE_LIMIT * 2; read++) {
      await expect(guard(limiter).canActivate(context('GET').executionContext)).resolves.toBe(true);
    }
    expect(limiter.size).toBe(0);
  });
});
