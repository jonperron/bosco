import { randomUUID } from 'node:crypto';
import { readFileSync } from 'node:fs';

import { expect, test } from './fixtures';

const apiVersion = (
  JSON.parse(readFileSync(new URL('../../api/package.json', import.meta.url), 'utf8')) as {
    version: string;
  }
).version;

test('settings page loads in French and shows the API health', async ({ page }) => {
  await page.goto('/#settings');

  await expect(page.getByRole('heading', { name: 'Langue' })).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'fr');
  await expect(page.getByText(`Service en bonne santé (v${apiVersion},`)).toBeVisible();
});

test('switching to English updates the page and survives a reload', async ({ page }) => {
  await page.goto('/#settings');
  await page.getByRole('button', { name: 'English' }).click();

  await expect(page.getByRole('heading', { name: 'Language' })).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');

  await page.reload();

  await expect(page.getByRole('heading', { name: 'Language' })).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await expect(page.getByText(`Service in good health (v${apiVersion},`)).toBeVisible();
});

test('local mode: the local manager is shown, with no sign-in link', async ({ page }) => {
  await page.goto('/#settings');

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
  await expect(page.getByRole('navigation', { name: 'Navigation principale' })).toBeVisible();
});

test('each sidebar link opens its own page, and back returns to the previous one', async ({
  page,
}) => {
  await page.goto('/');
  const nav = page.getByRole('navigation', { name: 'Navigation principale' });

  await nav.getByRole('link', { name: 'Équipes' }).click();
  await expect(page).toHaveURL(/#teams$/);
  await expect(page.getByRole('form', { name: 'Nouvelle équipe' })).toBeVisible();
  await expect(page.getByRole('form', { name: 'Ajouter une personne' })).toHaveCount(0);

  await nav.getByRole('link', { name: 'Paramètres' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Paramètres' })).toBeVisible();
  await expect(page.getByRole('form', { name: 'Nouvelle équipe' })).toHaveCount(0);

  await page.goBack();
  await expect(page.getByRole('form', { name: 'Nouvelle équipe' })).toBeVisible();
});

test('local mode: the manager adds a person and sees them listed', async ({ page }) => {
  // Unique per run: the e2e database may outlive one run.
  const email = `e2e.${randomUUID()}@example.com`;
  await page.goto('/#people');

  const form = page.getByRole('form', { name: 'Ajouter une personne' });
  await form.getByLabel('Nom').fill('Personne E2E');
  await form.getByLabel('E-mail').fill(email);
  await form.getByRole('button', { name: 'Ajouter' }).click();

  await expect(page.getByRole('status').filter({ hasText: 'ajouté(e)' })).toHaveText(
    'Personne E2E ajouté(e).',
  );
  await expect(page.getByRole('listitem').filter({ hasText: email })).toBeVisible();

  // The person opens on a page of their own, which survives a reload.
  // Earlier runs may have left people with the same name: pick the row with this run's email.
  const row = page.getByRole('listitem').filter({ hasText: email });
  await row.getByRole('link', { name: 'Personne E2E' }).click();
  await expect(page).toHaveURL(/#person-[0-9a-f-]{36}$/);
  await page.reload();
  await expect(page.getByText(email)).toBeVisible();
  await expect(page.getByRole('button', { name: 'Modifier Personne E2E' })).toBeVisible();
});
