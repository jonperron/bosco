import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: the manager creates a team, adds a person, then removes them', async ({
  page,
}) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const person = `Membre ${run}`;
  const team = `Équipe ${run}`;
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
  await expect(teams.getByRole('heading', { name: team, level: 3 })).toBeVisible();

  const addMember = teams.getByRole('form', { name: 'Ajouter un membre' });
  await addMember.getByLabel('Personne').selectOption({ label: person });
  await addMember.getByRole('button', { name: 'Ajouter' }).click();
  const members = teams.getByRole('list', { name: 'Membres' });
  await expect(members.getByText(person)).toBeVisible();

  await teams.getByRole('button', { name: `Retirer ${person} de l’équipe` }).click();
  await expect(teams.getByText(`${person} retiré(e) de l’équipe.`)).toBeVisible();
  const remove = teams.getByRole('button', { name: `Retirer ${person} de l’équipe` });
  await expect(remove).toHaveCount(0);
});
