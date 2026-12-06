import { expect, test as base } from '@playwright/test';
import type { Page } from '@playwright/test';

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
        // feeds.spec.ts follows a loopback feed: the SSRF guard answers 422 by design.
        const refusedFeed =
          message.location().url.endsWith('/api/modules/feeds/feeds') &&
          message.text().includes('422');
        if (message.type() === 'error' && !signedOutCheck && !notPlaced && !refusedFeed) {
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

export { expect };
