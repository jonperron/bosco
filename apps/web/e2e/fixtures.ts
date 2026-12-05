import { expect, test as base } from '@playwright/test';
import type { Page } from '@playwright/test';

import { RUST_ONLY_MODULES, rustBackend } from './backends';

/**
 * Fails any test whose page logs a console error or throws: CSP violations
 * surface as console errors, so a policy that blocks the app is caught here.
 */
export const test = base.extend<{ pageProblems: void }>({
  pageProblems: [
    async ({ page }, use) => {
      const problems: string[] = [];
      page.on('console', (message) => {
        // Signed out, /api/auth/me answers 401 by design; Chromium logs every non-2xx load.
        const signedOutCheck =
          message.location().url.endsWith('/api/auth/me') && message.text().includes('401');
        // A person on no career path: the placement answers 404 placement_not_found by design.
        const notPlaced =
          message.location().url.endsWith('/placement') && message.text().includes('404');
        if (message.type() === 'error' && !signedOutCheck && !notPlaced) {
          problems.push(`console: ${message.text()}`);
        }
      });
      page.on('pageerror', (error) => problems.push(`pageerror: ${error.message}`));
      await use();
      expect(problems).toEqual([]);
    },
    { auto: true },
  ],
});

/**
 * The manager key outlives a run, and specs running in parallel race to create it: through the
 * request API, a 409 (already there) is fine and is not logged as a page console error.
 */
export async function ensureManagerKey(page: Page, baseURL: string | undefined): Promise<void> {
  const created = await page.request.post('/api/manager-key', {
    headers: { Origin: baseURL ?? '' },
  });
  expect([204, 409]).toContain(created.status());
}

/**
 * Call at the top of a spec file for a module only the Rust API serves (RUST_ONLY_MODULES in
 * backends.ts): the plain Nest run skips the file, with the reason in the report.
 */
export function skipUnlessRustBackend(module: string): void {
  if (!RUST_ONLY_MODULES.includes(module)) {
    throw new Error(`Add ${module} to RUST_ONLY_MODULES (e2e/backends.ts) first`);
  }
  base.skip(!rustBackend, `${module} is served by the Rust API only: run with E2E_BACKEND=rust`);
}

export { expect };
