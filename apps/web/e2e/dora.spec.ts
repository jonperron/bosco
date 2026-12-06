import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

test('local mode: a token, a deployment posted by CI, the figure counts it', async ({ page }) => {
  // Unique per run: the e2e database may outlive one run.
  const run = randomUUID().slice(0, 8);
  const team = `Dora ${run}`;
  await page.goto('/#teams');
  const newTeam = page.getByRole('form', { name: 'Nouvelle équipe' });
  await newTeam.getByLabel('Nom de l’équipe').fill(team);
  await newTeam.getByRole('button', { name: 'Créer' }).click();
  await expect(page.locator('#teams').getByRole('button', { name: team })).toBeVisible();

  await page.getByRole('navigation').getByRole('link', { name: 'DORA' }).click();
  const dora = page.getByRole('region', { name: 'DORA', exact: true });
  await dora.getByLabel('Équipe').selectOption({ label: team });
  const figures = dora.getByRole('list', { name: `Métriques DORA, ${team}` });
  await expect(figures.getByRole('button', { name: /^Fréquence de déploiement/ })).toContainText(
    'Aucune donnée',
  );

  await dora.getByLabel('Libellé').fill(`Pipeline ${run}`);
  await dora.getByRole('button', { name: 'Créer un jeton' }).click();
  const created = dora.getByRole('region', { name: `Nouveau jeton : Pipeline ${run}` });
  const token = await created.getByLabel('Jeton', { exact: true }).inputValue();

  // The CI side: a machine client with the bearer token, no session and no Origin.
  const now = new Date();
  const committedAt = new Date(now.getTime() - 2 * 3600 * 1000).toISOString();
  const posted = await page.request.post('/api/ingest/modules/dora/deployments', {
    headers: { Authorization: `Bearer ${token}` },
    data: {
      externalId: `run-${run}`,
      service: 'web',
      deployedAt: now.toISOString(),
      outcome: 'success',
      rework: false,
      url: `https://ci.example.test/runs/${run}`,
      changes: [{ sha: 'abcdef1234', committedAt }],
    },
  });
  expect(posted.ok()).toBe(true);

  await created.getByRole('button', { name: 'Terminé' }).click();
  // A new period loads the overview again.
  await dora
    .getByLabel('Du', { exact: true })
    .fill(new Date(now.getTime() - 6 * 86_400_000).toISOString().slice(0, 10));
  const frequency = figures.getByRole('button', { name: /^Fréquence de déploiement/ });
  await expect(frequency).toContainText('1 déploiement');
  await expect(figures.getByRole('button', { name: /^Délai de livraison/ })).toContainText(
    /(^|\D)2\sheures/,
  );

  await frequency.click();
  const rows = dora.getByRole('table', { name: 'Déploiements' });
  await expect(rows.getByRole('link', { name: `run-${run}` })).toHaveAttribute(
    'rel',
    'noopener noreferrer',
  );
  await expect(dora.getByRole('table', { name: 'Jetons d’envoi' })).toContainText(
    `Pipeline ${run}`,
  );
});
