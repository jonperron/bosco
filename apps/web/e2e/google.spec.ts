import { expect, test } from './fixtures';

// Runs against the Google-mode server (playwright.config.ts, project "google").
test('signed out: the sign-in link points at the API login route', async ({ page }) => {
  await page.goto('/');

  const signIn = page.getByRole('link', { name: 'Se connecter avec Google' });
  await expect(signIn).toBeVisible();
  await expect(signIn).toHaveAttribute('href', '/api/auth/login');
});

test('a refused sign-in shows a short message and cleans the address bar', async ({ page }) => {
  await page.goto('/?auth_error=denied');

  await expect(page.getByRole('alert')).toHaveText(
    "Ce compte n'est pas autorisé à se connecter à cette installation.",
  );
  await expect(page).toHaveURL(/\/$/);
});

test('an expired session goes through the silent login once, then shows signed out', async ({
  page,
}) => {
  // Stands in for the API's redirect to Google, which then answered login_required.
  let silentLogins = 0;
  await page.route('**/api/auth/login?silent=1', (route) => {
    silentLogins += 1;
    return route.fulfill({ status: 302, headers: { location: '/' } });
  });
  // A manager who was signed in: re-armed at every load, so only the loop guard stops a loop.
  await page.addInitScript(() => localStorage.setItem('bosco.googleSignedIn', '1'));

  await page.goto('/#teams');

  await expect(page.getByRole('link', { name: 'Se connecter avec Google' })).toBeVisible();
  await expect(page).toHaveURL(/\/$/);
  expect(silentLogins).toBe(1);
});
