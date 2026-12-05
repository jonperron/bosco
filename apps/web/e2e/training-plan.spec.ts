import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: the manager sets a team budget, then charges a training item to it', async ({
  page,
}) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const person = `Apprenant ${run}`;
  const team = `Formation ${run}`;
  const year = new Date().getFullYear();
  await page.goto('/#people');

  const addPerson = page.getByRole('form', { name: 'Ajouter une personne' });
  await addPerson.getByLabel('Nom').fill(person);
  await addPerson.getByLabel('E-mail').fill(`e2e.${run}@example.com`);
  await addPerson.getByRole('button', { name: 'Ajouter' }).click();
  await expect(page.getByRole('listitem').filter({ hasText: person })).toBeVisible();

  await page
    .getByRole('navigation', { name: 'Navigation principale' })
    .getByRole('link', { name: 'Équipes' })
    .click();
  const teams = page.locator('#teams');
  const newTeam = teams.getByRole('form', { name: 'Nouvelle équipe' });
  await newTeam.getByLabel('Nom de l’équipe').fill(team);
  await newTeam.getByRole('button', { name: 'Créer' }).click();
  await teams.getByRole('button', { name: team }).click();
  const addMember = teams.getByRole('form', { name: 'Ajouter un membre' });
  await addMember.getByLabel('Personne').selectOption({ label: person });
  await addMember.getByRole('button', { name: 'Ajouter' }).click();
  await expect(teams.getByRole('list', { name: 'Membres' }).getByText(person)).toBeVisible();

  const budget = teams.getByRole('form', { name: `Montant alloué pour ${year}` });
  await budget.getByLabel('Alloué (EUR)').fill('5000');
  await budget.getByRole('button', { name: 'Enregistrer le budget' }).click();
  await expect(teams.getByText('Budget enregistré.')).toBeVisible();

  await page
    .getByRole('navigation', { name: 'Navigation principale' })
    .getByRole('link', { name: 'Mes personnes' })
    .click();
  await page.getByRole('link', { name: person, exact: true }).click();

  await page.getByRole('button', { name: `Plan de formation de ${person}` }).click();
  const tab = page.getByRole('region', { name: `Plan de formation de ${person}` });
  await tab.getByRole('button', { name: '+ Ajouter' }).click();
  const form = tab.getByRole('form', { name: 'Ajouter une formation' });
  await form.getByLabel('Formation', { exact: true }).fill('Cours de tests');
  await form.getByLabel('Coût').fill('1200');
  await form.getByRole('button', { name: 'Ajouter' }).click();

  // No team picked: the person is in exactly one of my teams, which the cost is charged to.
  const row = tab.getByRole('row', { name: /Cours de tests/ });
  await expect(row).toContainText(/1\s200,00\s€/);
  const pools = tab.getByRole('region', { name: `Budget ${year}` });
  await expect(pools).toContainText(team);
  await expect(pools).toContainText(/Alloué5\s000,00\s€/);
  await expect(pools).toContainText(/Prévu1\s200,00\s€/);
});
