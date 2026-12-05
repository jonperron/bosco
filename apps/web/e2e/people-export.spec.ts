import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';

import { expect, test } from './fixtures';

test('local mode: the manager downloads the export of a person they manage', async ({ page }) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const email = `e2e.${run}@example.com`;
  await page.goto('/#people');

  const form = page.getByRole('form', { name: 'Ajouter une personne' });
  await form.getByLabel('Nom').fill(`Export ${run}`);
  await form.getByLabel('E-mail').fill(email);
  await form.getByRole('button', { name: 'Ajouter' }).click();

  await page.getByRole('link', { name: `Export ${run}`, exact: true }).click();
  const download = page.waitForEvent('download');
  await page.getByRole('button', { name: `Plus d’actions pour Export ${run}` }).click();
  await page.getByRole('button', { name: `Exporter les données de Export ${run}` }).click();
  const file = await download;

  expect(file.suggestedFilename()).toMatch(
    new RegExp(`^bosco-export-export-${run}-\\d{4}-\\d{2}-\\d{2}\\.json$`),
  );
  const body = JSON.parse(await readFile(await file.path(), 'utf8')) as {
    person: { email: string };
  };
  expect(body.person.email).toBe(email);
  await expect(page.getByText(`Données de Export ${run} téléchargées.`)).toBeVisible();
});

test('local mode: the manager erases a person they manage, after confirming', async ({ page }) => {
  const run = randomUUID().slice(0, 8);
  const name = `Erase ${run}`;
  await page.goto('/#people');

  const form = page.getByRole('form', { name: 'Ajouter une personne' });
  await form.getByLabel('Nom').fill(name);
  await form.getByLabel('E-mail').fill(`e2e.${run}@example.com`);
  await form.getByRole('button', { name: 'Ajouter' }).click();

  await page.getByRole('link', { name, exact: true }).click();
  await page.getByRole('button', { name: `Plus d’actions pour ${name}` }).click();
  await page.getByRole('button', { name: `Effacer toutes les données de ${name}` }).click();
  const confirm = page.getByRole('group', { name: `Effacer ${name} ?` });
  await confirm.getByRole('button', { name: 'Effacer définitivement' }).click();

  await expect(page.getByText(`${name} effacé(e).`)).toBeVisible();
  await page.getByRole('link', { name: 'Retour à mes personnes' }).click();
  await expect(page.getByRole('form', { name: 'Ajouter une personne' })).toBeVisible();
  await expect(page.getByRole('listitem').filter({ hasText: name })).toHaveCount(0);
});
