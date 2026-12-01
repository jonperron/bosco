import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: the manager starts a 1:1, fills it in, and finds it again', async ({ page }) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const person = `Personne ${run}`;
  await page.goto('/');

  // The manager key outlives a run too: create it only the first time.
  const key = page.locator('#encryption-key');
  const create = key.getByRole('button', { name: 'Créer ma clé de chiffrement' });
  const ready = key.getByText('Votre clé de chiffrement est en place.');
  await expect(create.or(ready)).toBeVisible();
  if (await create.isVisible()) await create.click();
  await expect(ready).toBeVisible();

  const addPerson = page.getByRole('form', { name: 'Ajouter une personne' });
  await addPerson.getByLabel('Nom').fill(person);
  await addPerson.getByLabel('E-mail').fill(`e2e.${run}@example.com`);
  await addPerson.getByRole('button', { name: 'Ajouter' }).click();

  await page.getByRole('button', { name: `1:1 avec ${person}` }).click();
  const tab = page.getByRole('region', { name: `1:1 avec ${person}` });
  await tab.getByRole('button', { name: 'Démarrer un 1:1' }).click();
  await expect(tab.getByText('Chiffré · vous seul(e)')).toBeVisible();

  const agenda = tab.getByRole('form', { name: 'Ajouter à l’ordre du jour' });
  await agenda.getByLabel('Point de l’ordre du jour').fill('Rotation d’astreinte');
  await agenda.getByRole('button', { name: 'Ajouter à l’ordre du jour' }).click();
  await expect(tab.getByRole('list', { name: 'Ordre du jour' })).toContainText(
    'Rotation d’astreinte',
  );
  await tab.getByLabel('Notes privées').fill('Notes chiffrées');
  await tab.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(tab.getByText('Enregistré.')).toBeVisible();

  // Closed and opened again: everything comes back decrypted from the API.
  const opener = page.getByRole('button', { name: `1:1 avec ${person}` });
  await opener.click();
  await opener.click();
  await expect(tab.getByLabel('Notes privées')).toHaveValue('Notes chiffrées');
  await expect(tab.getByRole('list', { name: 'Ordre du jour' })).toContainText(
    'Rotation d’astreinte',
  );
});
