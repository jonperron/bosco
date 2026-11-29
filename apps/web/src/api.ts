import { createApiClient } from '@bosco/api-client';

import { startSilentSignIn } from './silent-sign-in';

/**
 * The single API client of the app. Every HTTP call must go through it:
 * a hand-written fetch would bypass the committed OpenAPI contract.
 * Relative URLs only: the API serves the app (Vite proxies /api in dev), so every call is
 * same-origin, which the session cookie and the API's Origin checks rely on.
 */
export const apiClient = createApiClient('');

// The one place every 401 passes: an expired Google session is renewed silently (Google mode).
apiClient.use({
  onResponse({ response }) {
    if (response.status === 401) startSilentSignIn();
    return undefined;
  },
});
