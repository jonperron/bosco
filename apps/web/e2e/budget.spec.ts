import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: the manager allocates for licences, adds one and sees what is left', async ({
  page,
}) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const team = `Budget ${run}`;
  const licence = `Licence ${run}`;
  await page.goto('/#teams');
  const newTeam = page.getByRole('form', { name: 'Nouvelle équipe' });
  await newTeam.getByLabel('Nom de l’équipe').fill(team);
  await newTeam.getByRole('button', { name: 'Créer' }).click();
  await expect(page.locator('#teams').getByRole('button', { name: team })).toBeVisible();

  await page.getByRole('navigation').getByRole('link', { name: 'Budget' }).click();
  const budget = page.getByRole('region', { name: 'Budget', exact: true });
  await budget.getByLabel('Équipe').selectOption({ label: team });
  const year = new Date().getFullYear();
  const overview = budget.getByRole('table', { name: `Budget ${year}, ${team}` });
  const licences = overview.getByRole('row').filter({
    has: page.getByRole('rowheader', { name: 'Licences' }),
  });

  await licences.getByLabel(/^Alloué, Licences/).fill('1000');
  await licences.getByRole('button', { name: 'Enregistrer Licences' }).click();
  await expect(budget.getByText('Allocation enregistrée.')).toBeVisible();
  await expect(licences.getByRole('cell').last()).toContainText('1 000,00');

  await licences.getByRole('button', { name: /voir les lignes Licences/ }).click();
  const rows = budget.getByRole('region', { name: 'Licences' });
  await rows.getByRole('button', { name: 'Ajouter une licence' }).click();
  const form = rows.getByRole('form', { name: 'Nouvelle licence' });
  await form.getByLabel('Nom').fill(licence);
  await form.getByLabel('Postes').fill('2');
  await form.getByLabel(/^Coût unitaire/).fill('10');
  await form.getByRole('button', { name: 'Enregistrer' }).click();

  // 2 seats x 10 a month x 12 = 240 used, so 760 left.
  await expect(rows.getByRole('row').filter({ hasText: licence })).toContainText('240,00');
  await expect(licences.getByRole('cell').last()).toContainText('760,00');
});
