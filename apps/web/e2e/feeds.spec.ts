import { expect, test } from './fixtures';

// shortcut: the shipped binary fetches public addresses only, so no local fixture feed can be
// followed here; the add, read and mark-read flow with items is covered by the component tests
// and the API's integration tests. Upgrade once the e2e binary can fetch a loopback test feed.
test('local mode: the feeds page opens from the sidebar and explains a refused address', async ({
  page,
}) => {
  await page.goto('/#home');
  await expect(page.getByRole('heading', { name: 'À traiter : veille' })).toBeVisible();

  await page.getByRole('navigation').getByRole('link', { name: 'Veille' }).click();
  const feeds = page.getByRole('region', { name: 'Veille', exact: true });
  await expect(feeds.getByRole('heading', { name: 'À lire' })).toBeVisible();

  const form = feeds.getByRole('form', { name: 'Suivre un flux' });
  await form.getByLabel(/Adresse du flux/).fill('http://127.0.0.1:9/feed.xml');
  await form.getByRole('button', { name: 'Suivre' }).click();
  await expect(feeds.getByRole('alert')).toHaveText(
    'Cette adresse mène à un réseau privé ou local, que Bosco ne consulte pas.',
  );
});
