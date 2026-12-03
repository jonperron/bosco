import { describe, expect, it } from 'vitest';

import { GOOGLE_ISSUER } from '@/auth/auth.service.js';
import { resolveOidcIssuer, TEST_OIDC_ISSUER_KEY } from '@/auth/test-issuer.js';
import { EnvValidationError } from '@/config/env.js';

const resolve = (value: string | undefined, nodeEnv: string | undefined = 'test', google = true) =>
  resolveOidcIssuer({ [TEST_OIDC_ISSUER_KEY]: value, NODE_ENV: nodeEnv }, google);

function refusal(run: () => unknown): string {
  try {
    run();
  } catch (error) {
    expect(error).toBeInstanceOf(EnvValidationError);
    return (error as EnvValidationError).issues.join('; ');
  }
  throw new Error('expected the override to be refused');
}

describe('resolveOidcIssuer', () => {
  it.each([undefined, '', '  '])('keeps Google when the override is %j', (value) => {
    expect(resolve(value)).toBe(GOOGLE_ISSUER);
    expect(resolve(value, 'production')).toBe(GOOGLE_ISSUER);
  });

  it.each([
    ['http://127.0.0.1:4100', 'http://127.0.0.1:4100'],
    ['http://127.0.0.1:4100/', 'http://127.0.0.1:4100'],
    [' http://[::1]:4100 ', 'http://[::1]:4100'],
  ])('accepts the loopback stub %s', (value, issuer) => {
    expect(resolve(value)).toBe(issuer);
  });

  it.each([
    'https://accounts.google.com',
    'https://127.0.0.1:4100',
    'http://localhost:4100',
    'http://127.0.0.2:4100',
    'http://10.0.0.1:4100',
    'http://issuer.example.test:4100',
    'http://127.0.0.1',
    'http://127.0.0.1:4100/realms/test',
    'http://127.0.0.1:4100/?x=1',
    'http://user:pass@127.0.0.1:4100',
    'not a url',
  ])('refuses %s: only a loopback http origin with a port', (value) => {
    expect(refusal(() => resolve(value))).toContain(TEST_OIDC_ISSUER_KEY);
  });

  it.each(['production', 'development', '', undefined])(
    'refuses any override unless NODE_ENV is test, here %j (the Docker image sets production)',
    (nodeEnv) => {
      const environment = { [TEST_OIDC_ISSUER_KEY]: 'http://127.0.0.1:4100', NODE_ENV: nodeEnv };
      expect(refusal(() => resolveOidcIssuer(environment, true))).toContain('NODE_ENV=test');
    },
  );

  it('refuses an override in local mode, where nothing would read it', () => {
    expect(refusal(() => resolve('http://127.0.0.1:4100', 'test', false))).toContain(
      'GOOGLE_AUTH_ENABLED',
    );
  });
});
