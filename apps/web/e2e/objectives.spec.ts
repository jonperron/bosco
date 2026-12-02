import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: the manager sets an objective, adds a key result and links a 1:1', async ({
  page,
}) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const person = `Objectif ${run}`;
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

  const oneOnOnes = page.getByRole('region', { name: `1:1 avec ${person}` });
  await page.getByRole('button', { name: `1:1 avec ${person}` }).click();
  await oneOnOnes.getByRole('button', { name: 'Démarrer un 1:1' }).click();
  await expect(oneOnOnes.getByText('Chiffré · vous seul(e)')).toBeVisible();

  await page.getByRole('button', { name: `Objectifs de ${person}` }).click();
  const tab = page.getByRole('region', { name: `Objectifs de ${person}` });
  await expect(tab.getByText(/Aucun objectif pour \d{4}/)).toBeVisible();
  await tab.getByRole('button', { name: '+ Ajouter un objectif' }).click();
  const form = tab.getByRole('form', { name: 'Ajouter un objectif' });
  await form.getByLabel('Objectif').fill('Mener la migration');
  await form.getByRole('button', { name: 'Ajouter' }).click();

  const card = tab.getByRole('article', { name: 'Mener la migration' });
  await expect(card).toContainText('En bonne voie');
  await expect(tab.getByText('0 sur 1 atteints')).toBeVisible();

  await card.getByLabel('Nouveau résultat clé').fill('Ancien service éteint');
  await card.getByRole('button', { name: 'Ajouter le résultat clé' }).click();
  await expect(card.getByRole('list', { name: 'Résultats clés' })).toContainText(
    'Ancien service éteint',
  );

  await card.getByRole('button', { name: 'Lier le 1:1' }).click();
  await expect(card.getByText('Abordé dans 1 1:1')).toBeVisible();
  await expect(card.getByRole('list', { name: '1:1 liés' }).getByRole('listitem')).toHaveCount(1);

  await card.getByRole('button', { name: 'Modifier : Mener la migration' }).click();
  const edit = card.getByRole('form', { name: 'Modifier l’objectif' });
  await edit.getByLabel('Statut').selectOption({ label: 'Atteint' });
  await edit.getByLabel('Progression (%)').fill('100');
  await edit.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(card).toContainText('Atteint');
  await expect(tab.getByText('1 sur 1 atteints')).toBeVisible();
});
