import { randomUUID } from 'node:crypto';
import { readFileSync } from 'node:fs';

import { expect, test } from './fixtures';

const apiVersion = (
  JSON.parse(readFileSync(new URL('../../api/package.json', import.meta.url), 'utf8')) as {
    version: string;
  }
).version;

test('home page loads in French and shows the API health', async ({ page }) => {
  await page.goto('/');

  await expect(page.getByText('Le socle de votre outillage managérial')).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'fr');
  await expect(page.getByText(`Service en bonne santé (v${apiVersion},`)).toBeVisible();
});

test('switching to English updates the page and survives a reload', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'English' }).click();

  await expect(page.getByText('The foundation of your management tooling')).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');

  await page.reload();

  await expect(page.getByText('The foundation of your management tooling')).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await expect(page.getByText(`Service in good health (v${apiVersion},`)).toBeVisible();
});

test('local mode: the local manager is shown, with no sign-in link', async ({ page }) => {
  await page.goto('/');

  await expect(
    page.getByText('Vous travaillez en tant que Local manager (mode local)'),
  ).toBeVisible();
  await expect(page.getByRole('link', { name: 'Se connecter avec Google' })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Se déconnecter' })).toHaveCount(0);
});

test('a deep link still serves the app', async ({ page }) => {
  const response = await page.goto('/people/42');

  expect(response?.status()).toBe(200);
  // A redirect to / would also end on a 200 home page.
  await expect(page).toHaveURL(/\/people\/42$/);
  await expect(page.getByText('Le socle de votre outillage managérial')).toBeVisible();
});

test('local mode: the manager adds a person and sees them listed', async ({ page }) => {
  // Unique per run: the e2e database may outlive one run.
  const email = `e2e.${randomUUID()}@example.com`;
  await page.goto('/');

  const form = page.getByRole('form', { name: 'Ajouter une personne' });
  await form.getByLabel('Nom').fill('Personne E2E');
  await form.getByLabel('E-mail').fill(email);
  await form.getByRole('button', { name: 'Ajouter' }).click();

  await expect(page.getByRole('status').filter({ hasText: 'ajouté(e)' })).toHaveText(
    'Personne E2E ajouté(e).',
  );
  await expect(page.getByRole('listitem').filter({ hasText: email })).toBeVisible();
});
