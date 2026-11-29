import { ForbiddenException, type ExecutionContext } from '@nestjs/common';
import { describe, expect, it } from 'vitest';

import type { AuthService } from '@/auth/auth.service.js';
import { SessionGuard } from '@/auth/session.guard.js';
import { WriteLimiter } from '@/auth/write-limit.js';

const PUBLIC_URL = 'https://bosco.example.test';
const ACCOUNT = { id: 'account-1' };

/** Google mode with a valid session cookie: only the Origin check can refuse. */
function guard(): SessionGuard {
  const auth = {
    mode: 'google',
    googleSetting: () => PUBLIC_URL,
    findAccount: () => Promise.resolve(ACCOUNT),
  };
  return new SessionGuard(auth as unknown as AuthService, new WriteLimiter());
}

function context(method: string, origin?: string): ExecutionContext {
  const headers: Record<string, string> = { cookie: '__Host-bosco_session=token' };
  if (origin !== undefined) headers['origin'] = origin;
  const request = { method, headers };
  return { switchToHttp: () => ({ getRequest: () => request }) } as unknown as ExecutionContext;
}

describe('SessionGuard in Google mode (CSRF)', () => {
  it.each(['POST', 'PUT', 'PATCH', 'DELETE'])(
    'refuses a %s whose Origin is not the app (cross-site, opaque or absent)',
    async (method) => {
      for (const origin of ['https://evil.example', 'null', undefined]) {
        await expect(guard().canActivate(context(method, origin))).rejects.toBeInstanceOf(
          ForbiddenException,
        );
      }
    },
  );

  it('accepts a write from the app itself', async () => {
    await expect(guard().canActivate(context('POST', PUBLIC_URL))).resolves.toBe(true);
  });

  it.each(['GET', 'HEAD', 'OPTIONS'])('accepts a %s without Origin', async (method) => {
    await expect(guard().canActivate(context(method))).resolves.toBe(true);
  });
});
