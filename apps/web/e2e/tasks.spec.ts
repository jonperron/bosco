import { randomUUID } from 'node:crypto';

import { expect, test } from './fixtures';

/** Today in the browser's calendar: the e2e browser runs on this machine. */
function today(): string {
  const now = new Date();
  const pad = (value: number) => String(value).padStart(2, '0');
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

test('local mode: the manager adds a task, ticks it, drags it to a time and undates it', async ({
  page,
}) => {
  // Unique per run: the e2e database may outlive one run.
  const title = `Tâche ${randomUUID().slice(0, 8)}`;
  await page.goto('/#tasks');

  const screen = page.getByRole('region', { name: 'Tâches', exact: true });
  const quickAdd = screen.getByRole('form', { name: 'Ajouter une tâche' });
  await quickAdd.getByLabel('Tâche').fill(title);
  await quickAdd.getByLabel('Date (facultative)').fill(today());
  await quickAdd.getByRole('button', { name: 'Ajouter' }).click();

  // The today card is on the home page; the Tasks page is its own screen.
  const navigation = page.getByRole('navigation');
  await navigation.getByRole('link', { name: 'Accueil' }).click();
  const todayCard = page.getByRole('region', { name: 'Tâches du jour' });
  const done = todayCard.getByRole('checkbox', { name: title });
  // A click, not check(): the box follows the saved task, after the round trip.
  await done.click();
  await expect(done).toBeChecked();
  await navigation.getByRole('link', { name: 'Tâches', exact: true }).click();

  const calendar = screen.getByRole('table');
  const chip = calendar.getByRole('button', { name: `Modifier : ${title}` });
  const tenOClock = calendar.getByRole('row').filter({
    has: page.getByRole('rowheader', { name: '10:00' }),
  });
  await expect(chip).toBeVisible();
  // The column of today: the all-day row's cell that holds the chip, by index.
  const allDayCells = calendar
    .getByRole('row')
    .filter({ has: page.getByRole('rowheader', { name: 'Journée' }) })
    .getByRole('cell');
  const column = await allDayCells.evaluateAll(
    (cells, name) => cells.findIndex((cell) => cell.textContent?.includes(name) ?? false),
    title,
  );
  await chip.dragTo(tenOClock.getByRole('cell').nth(column));
  await expect(tenOClock.getByRole('button', { name: `Modifier : ${title}` })).toContainText(
    '10:00',
  );

  await tenOClock.getByRole('button', { name: `Modifier : ${title}` }).click();
  const form = screen.getByRole('form', { name: 'Modifier la tâche' });
  await form.getByLabel('Date').fill('');
  await form.getByRole('button', { name: 'Enregistrer' }).click();
  await expect(screen.getByRole('region', { name: 'Sans date' }).getByText(title)).toBeVisible();
  await expect(calendar.getByRole('button', { name: `Modifier : ${title}` })).toHaveCount(0);
});
