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
        if (message.type() === 'error' && !signedOutCheck) {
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
