import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: the career profile counts what the training plan holds', async ({ page }) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const person = `Profil ${run}`;
  await page.goto('/#people');

  const addPerson = page.getByRole('form', { name: 'Ajouter une personne' });
  await addPerson.getByLabel('Nom').fill(person);
  await addPerson.getByLabel('E-mail').fill(`e2e.profile.${run}@example.com`);
  await addPerson.getByRole('button', { name: 'Ajouter' }).click();
  await expect(page.getByRole('listitem').filter({ hasText: person })).toBeVisible();
  await page.getByRole('link', { name: person, exact: true }).click();

  await page.getByRole('button', { name: `Profil de carrière de ${person}` }).click();
  let profile = page.getByRole('region', { name: `Profil de carrière de ${person}` });
  await expect(profile).toContainText(`${person} n’est sur aucun parcours de carrière`);
  const data = profile.getByRole('region', { name: 'Données de cette fiche' });
  await expect(data).toContainText('Actions de formation0');
  await expect(profile.getByRole('region', { name: 'Historique' })).toContainText(
    'Rien d’enregistré',
  );

  // The path is edited on the training plan: the profile only links to it.
  await profile.getByRole('button', { name: 'Modifier dans le plan de formation' }).click();
  await expect(page.getByRole('button', { name: `Plan de formation de ${person}` })).toBeFocused();
  await expect(profile).toBeHidden();
  const tab = page.getByRole('region', { name: `Plan de formation de ${person}` });
  await tab.getByRole('button', { name: '+ Ajouter' }).click();
  const form = tab.getByRole('form', { name: 'Ajouter une formation' });
  await form.getByLabel('Formation', { exact: true }).fill('Cours de tests');
  await form.getByRole('button', { name: 'Ajouter' }).click();
  await expect(tab.getByRole('row', { name: /Cours de tests/ })).toBeVisible();

  await page.getByRole('button', { name: `Profil de carrière de ${person}` }).click();
  profile = page.getByRole('region', { name: `Profil de carrière de ${person}` });
  await expect(profile.getByRole('region', { name: 'Données de cette fiche' })).toContainText(
    'Actions de formation1',
  );
});
