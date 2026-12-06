import { randomUUID } from 'node:crypto';

import type { Browser, Page } from '@playwright/test';

import { expect, test } from './fixtures';
import { startSmtpSink } from './smtp-sink';
import type { CapturedMail } from './smtp-sink';

// The same port as SMTP_URL in playwright.config.ts.
const SMTP_PORT = Number(process.env['E2E_SMTP_PORT'] ?? 2525);
const TOKEN_LINK = /\/s#([A-Za-z0-9_-]{43})/;

/** The newest link mailed to `email`, once it arrived (the send job polls every 2 s). */
async function linkFor(mails: CapturedMail[], email: string, after = 0): Promise<string> {
  let token = '';
  await expect
    .poll(
      () => {
        const sent = mails.filter((mail) => mail.to === email);
        token = sent.length > after ? (TOKEN_LINK.exec(sent.at(-1)?.body ?? '')?.[1] ?? '') : '';
        return token;
      },
      { timeout: 30_000 },
    )
    .not.toBe('');
  return token;
}

/** Answers the survey behind `token` in a fresh browser context: no session, like a report. */
async function answer(browser: Browser, baseURL: string, token: string, value: string) {
  const context = await browser.newContext({ baseURL });
  const page = await context.newPage();
  await page.goto(`/s#${token}`);
  // The token leaves the address bar as soon as the page has it.
  await expect(page).toHaveURL(/\/s$/);
  await page.getByRole('radio', { name: value, exact: true }).check();
  await page.getByRole('button', { name: 'Envoyer mes réponses' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Merci' })).toBeVisible();
  await context.close();
}

async function addPeople(page: Page, baseURL: string, run: string) {
  const headers = { Origin: baseURL };
  const people = [];
  for (const name of ['Alpha', 'Bravo', 'Charlie', 'Delta', 'Echo']) {
    const created = await page.request.post('/api/people', {
      headers,
      data: {
        displayName: `${name} ${run}`,
        email: `e2e.${name.toLowerCase()}.${run}@example.com`,
      },
    });
    expect(created.status()).toBe(201);
    people.push((await created.json()) as { id: string; email: string });
  }
  const team = await page.request.post('/api/teams', { headers, data: { name: `Sondés ${run}` } });
  expect(team.status()).toBe(201);
  const { id } = (await team.json()) as { id: string };
  for (const person of people) {
    const added = await page.request.post(`/api/teams/${id}/members`, {
      headers,
      data: { personId: person.id },
    });
    expect(added.status()).toBe(201);
  }
  return people.map((person) => person.email);
}

test('local mode: the manager opens a survey, five people answer, results show', async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(120_000);
  const origin = baseURL ?? '';
  const sink = await startSmtpSink(SMTP_PORT);
  try {
    // Unique per run: the e2e database may outlive one run.
    const run = randomUUID().slice(0, 8);
    const title = `Climat ${run}`;
    const emails = await addPeople(page, origin, run);

    await page.goto('/#surveys');
    const screen = page.getByRole('region', { name: 'Questionnaires', exact: true });
    await screen.getByRole('button', { name: 'Nouveau questionnaire' }).click();
    const form = screen.getByRole('form', { name: 'Nouveau questionnaire' });
    await form.getByLabel('Titre').fill(title);
    await form.getByLabel('Question', { exact: true }).fill('Comment allez-vous ?');
    await form.getByLabel('Équipe').selectOption({ label: `Sondés ${run}` });
    await form.getByRole('button', { name: 'Ajouter les membres de l’équipe' }).click();
    await expect(form.getByText(/^5 personnes choisies/)).toBeVisible();
    await form.getByRole('button', { name: 'Enregistrer le brouillon' }).click();

    const detail = screen.getByRole('article', { name: title });
    await detail.getByRole('button', { name: 'Ouvrir et envoyer les liens' }).click();
    await expect(detail.getByText('Ouvert', { exact: false }).first()).toBeVisible();

    const [first, second, third] = await Promise.all(
      emails.map((email) => linkFor(sink.mails, email)),
    );
    await answer(browser, origin, first ?? '', '4');
    await answer(browser, origin, second ?? '', '5');

    // A used link: the same "link not valid" page as an unknown one.
    const reused = await browser.newContext({ baseURL: origin });
    const reusedPage = await reused.newPage();
    await reusedPage.goto(`/s#${first ?? ''}`);
    await expect(
      reusedPage.getByRole('heading', { level: 1, name: 'Ce lien ne fonctionne pas' }),
    ).toBeVisible();
    await reused.close();

    // Home: the open survey still missing answers needs attention.
    await page.getByRole('navigation').getByRole('link', { name: 'Accueil' }).click();
    const missing = `Questionnaire « ${title} » : 3 réponses manquantes.`;
    await expect(page.getByText(missing)).toBeVisible();
    await page.getByRole('navigation').getByRole('link', { name: 'Questionnaires' }).click();

    // A reminder mails a new link to every recipient; an older link stops working.
    await screen.getByRole('button', { name: title }).click();
    await expect(detail.getByText(/une fois le questionnaire clos/)).toBeVisible();
    await expect(detail.getByText('Résultats', { exact: true })).toHaveCount(0);
    const remind = detail.getByRole('button', {
      name: 'Envoyer un rappel à tous les destinataires',
    });
    await remind.click();
    const reminded = await Promise.all(emails.map((email) => linkFor(sink.mails, email, 1)));
    expect(reminded[2]).not.toBe(third);
    for (const [index, value] of [
      [2, '3'],
      [3, '4'],
      [4, '4'],
    ] as const) {
      await answer(browser, origin, reminded[index] ?? '', value);
    }

    // Five answers, still open: counts only; closing shows the results.
    await screen.getByRole('button', { name: title }).click();
    await expect(remind).toBeDisabled();
    await expect(detail.getByText(/le prochain est possible/)).toBeVisible();
    await expect(detail.getByText('Moyenne : 4 sur 5')).toHaveCount(0);
    await detail.getByRole('button', { name: 'Clore le questionnaire' }).click();
    await expect(detail.getByText('Moyenne : 4 sur 5')).toBeVisible();
  } finally {
    await sink.close();
  }
});
