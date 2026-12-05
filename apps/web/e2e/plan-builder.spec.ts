import { randomUUID } from 'node:crypto';

import { ensureManagerKey, expect, test } from './fixtures';

test('local mode: the manager assesses, picks a skill, adds a training item, saves a plan', async ({
  page,
  baseURL,
}) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const person = `Plan ${run}`;
  const pathName = `Parcours ${run}`;
  const testing = `Tests ${run}`;
  const training = `Atelier ${run}`;
  await page.goto('/#people');

  const headers = { Origin: baseURL ?? '' };
  // Saving encrypts the 1:1 agenda item: the manager key must exist.
  await ensureManagerKey(page, baseURL);

  // Career paths have no screen yet: build one through the API, as the app itself would.
  const api = async (url: string, data: object, method: 'post' | 'put' = 'post') => {
    const response = await page.request[method](`/api/modules/career${url}`, {
      data,
      headers,
    });
    expect(response.ok()).toBe(true);
    return (await response.json()) as { id: string };
  };
  const path = await api('/career-paths', { name: pathName });
  await api(`/career-paths/${path.id}/levels`, { name: 'Ingénieur' });
  const senior = await api(`/career-paths/${path.id}/levels`, { name: 'Senior' });
  const competency = await api(`/career-paths/${path.id}/competencies`, { name: testing });
  await api(
    `/career-paths/${path.id}/cells/${senior.id}/${competency.id}`,
    { expectedLevel: 4, description: '' },
    'put',
  );

  const addPerson = page.getByRole('form', { name: 'Ajouter une personne' });
  await addPerson.getByLabel('Nom').fill(person);
  await addPerson.getByLabel('E-mail').fill(`e2e.plan.${run}@example.com`);
  await addPerson.getByRole('button', { name: 'Ajouter' }).click();

  await page.getByRole('link', { name: person, exact: true }).click();
  await page.getByRole('button', { name: `Plan de formation de ${person}` }).click();
  const tab = page.getByRole('region', { name: `Plan de formation de ${person}` });
  await tab.getByRole('button', { name: `Construire un plan pour ${person}` }).click();
  const builder = tab.locator('.plan-builder');

  // Step 1: person and target.
  const target = builder.getByRole('form', { name: 'Parcours de carrière' });
  await target.getByLabel('Parcours').selectOption({ label: pathName });
  await target.getByLabel('Niveau actuel').selectOption({ label: 'Ingénieur' });
  await target.getByLabel('Niveau visé').selectOption({ label: 'Senior' });
  await target.getByRole('button', { name: 'Suivant' }).click();

  // Step 2: the gap analysis, with the assessment typed in place.
  const row = builder.getByRole('row', { name: new RegExp(testing) });
  await expect(row).toContainText('Pas encore évaluée');
  await row.getByRole('button', { name: `Évaluer : ${testing}` }).click();
  const assess = builder.getByRole('form', { name: `Évaluer : ${testing}` });
  await assess.getByLabel('Auto-évaluation (ce que la personne a dit)').selectOption('3');
  await assess.getByLabel('Votre niveau').selectOption('2');
  await assess.getByRole('button', { name: 'Enregistrer l’évaluation' }).click();
  await expect(row).toContainText('+2 niveaux');
  await expect(row).toContainText('parlez-en avant de choisir');
  await builder.getByRole('button', { name: 'Suivant' }).click();

  // Step 3: pick; step 4: add a training item, agree and save.
  await builder.getByRole('checkbox', { name: new RegExp(testing) }).check();
  await builder.getByRole('button', { name: 'Suivant' }).click();
  await expect(builder.getByLabel('Point de l’ordre du jour du 1:1')).toHaveValue(
    `Valider le plan de développement : ${testing}`,
  );
  await builder.getByRole('button', { name: '+ Ajouter' }).click();
  const item = builder.getByRole('form', { name: 'Ajouter une formation' });
  await item.getByLabel('Formation', { exact: true }).fill(training);
  await item.getByLabel('Compétence').selectOption({ label: testing });
  await item.getByRole('button', { name: 'Ajouter', exact: true }).click();
  const added = builder.getByRole('list', { name: 'Formations à ajouter' });
  await expect(added).toContainText(training);
  await builder.getByRole('button', { name: 'Enregistrer le plan' }).click();
  await expect(builder.getByRole('status')).toContainText('Plan enregistré : 1 compétence');
  await expect(builder.getByRole('status')).toContainText('1 formation ajoutée en brouillon');

  // The training plan reloaded: the picked skill is there, as a draft, now 2 towards 4.
  const skills = tab.getByRole('list', { name: 'Compétences à développer' }).first();
  await expect(skills).toContainText(`${testing}`);
  await expect(skills).toContainText('niveau 2 vers 4');
  await expect(skills).toContainText('brouillon');
  // The training item too, as a draft.
  await expect(tab.getByRole('row', { name: new RegExp(training) })).toContainText('brouillon');
});
