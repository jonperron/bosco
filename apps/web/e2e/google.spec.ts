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
