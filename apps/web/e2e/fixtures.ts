import { expect, test as base } from '@playwright/test';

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

export { expect };
