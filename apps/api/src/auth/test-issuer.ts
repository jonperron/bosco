import { EnvValidationError } from '../config/env.js';

import { GOOGLE_ISSUER } from './auth.service.js';

/**
 * Test-only: points sign-in at the stub issuer of the black-box suite instead of Google.
 * Deliberately outside the env schema and `.env.example`: no install is meant to set it.
 */
export const TEST_OIDC_ISSUER_KEY = 'BOSCO_TEST_OIDC_ISSUER';

const LOOPBACK_IPS = new Set(['127.0.0.1', '[::1]']);

/**
 * The OIDC issuer to trust: Google, unless the test override names a plain-HTTP issuer on a
 * loopback IP literal with an explicit port. Refused unless NODE_ENV=test (the Docker image sets
 * production), and in local mode. Loopback only: whoever serves it already runs code on the host.
 */
export function resolveOidcIssuer(
  environment: Readonly<Record<string, string | undefined>>,
  googleAuthEnabled: boolean,
): string {
  const raw = environment[TEST_OIDC_ISSUER_KEY]?.trim() ?? '';
  if (raw === '') return GOOGLE_ISSUER;
  // An allow-list: an install that leaves NODE_ENV unset still refuses the override.
  if (environment['NODE_ENV'] !== 'test') {
    throw new EnvValidationError([
      `${TEST_OIDC_ISSUER_KEY} is for tests only: it needs NODE_ENV=test`,
    ]);
  }
  if (!googleAuthEnabled) {
    throw new EnvValidationError([
      `${TEST_OIDC_ISSUER_KEY} is set but GOOGLE_AUTH_ENABLED is not true: remove it`,
    ]);
  }
  const url = URL.parse(raw);
  if (
    url === null ||
    url.protocol !== 'http:' ||
    !LOOPBACK_IPS.has(url.hostname) ||
    url.port === '' ||
    url.pathname !== '/' ||
    url.search !== '' ||
    url.hash !== '' ||
    url.username !== '' ||
    url.password !== ''
  ) {
    throw new EnvValidationError([
      `${TEST_OIDC_ISSUER_KEY} must be http://127.0.0.1:<port> or http://[::1]:<port>`,
    ]);
  }
  return url.origin;
}
