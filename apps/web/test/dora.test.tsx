import DoraPanel from '../src/dora/dora-panel';
import type { Deployment, Incident, Overview, Token } from '../src/dora/dora-api';
import { formatDuration } from '../src/dora/format';
import { i18n } from '../src/i18n';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Answer = { data?: unknown; error?: unknown; response: { status: number; ok?: boolean } };
type Call = (path: string, options?: unknown) => Promise<Answer>;

const mocks = vi.hoisted(() => ({
  get: vi.fn<Call>(),
  post: vi.fn<Call>(),
  del: vi.fn<Call>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
    POST: mocks.post,
    DELETE: mocks.del,
  }),
}));

// Wednesday 2 December 2026, 10:00 UTC.
const NOW = new Date(Date.UTC(2026, 11, 2, 10, 0));
const BASE = '/api/modules/dora';

const overview: Overview = {
  teamId: 'team-1',
  from: '2026-11-05',
  to: '2026-12-02',
  days: 28,
  deploymentFrequency: { value: 2.5, rows: 10 },
  leadTime: { value: 5400, rows: 3 },
  changeFailureRate: { value: 0.25, rows: 10 },
  reworkRate: { value: 0, rows: 10 },
  timeToRestore: { value: null, rows: 0 },
};

const deployment: Deployment = {
  id: 'dep-1',
  externalId: 'run-42',
  service: 'web',
  deployedAt: '2026-12-01T10:00:00Z',
  outcome: 'failure',
  rework: true,
  url: 'https://ci.example.test/runs/42',
  changes: [{ sha: '3f2a9c1d00', committedAt: '2026-12-01T08:30:00Z' }],
  changeCount: 3,
};

const incident: Incident = {
  id: 'inc-1',
  externalId: 'INC-7',
  service: 'api',
  startedAt: '2026-11-20T09:00:00Z',
  resolvedAt: '2026-11-20T12:00:00Z',
  url: 'https://tracker.example.test/INC-7',
};

const token: Token = {
  id: 'tok-1',
  teamId: 'team-1',
  label: 'Deploy pipeline',
  createdAt: '2026-11-01T10:00:00Z',
  lastUsedAt: null,
};

const ok = (data?: unknown): Answer => ({ data, response: { status: 200, ok: true } });

interface Lists {
  teams?: { id: string; name: string }[];
  overview?: Overview | null;
  deployments?: Deployment[];
  incidents?: Incident[];
  open?: Incident[];
  tokens?: Token[];
}

/** Answers each GET by its path; a null overview answers 503. */
function answer(lists: Lists = {}) {
  mocks.get.mockImplementation((path) => {
    if (path === '/api/teams') {
      return Promise.resolve(ok(lists.teams ?? [{ id: 'team-1', name: 'Platform' }]));
    }
    if (path === `${BASE}/overview`) {
      return Promise.resolve(
        lists.overview === null ? { response: { status: 503 } } : ok(lists.overview ?? overview),
      );
    }
    if (path === `${BASE}/deployments`) {
      return Promise.resolve(
        ok({ deployments: lists.deployments ?? [deployment], truncated: false }),
      );
    }
    if (path === `${BASE}/incidents`) {
      return Promise.resolve(
        ok({
          resolved: lists.incidents ?? [incident],
          resolvedTruncated: false,
          open: lists.open ?? [],
          openTruncated: false,
        }),
      );
    }
    if (path === `${BASE}/tokens`) return Promise.resolve(ok(lists.tokens ?? [token]));
    return Promise.resolve({ response: { status: 404 } });
  });
}

const queriesOf = (path: string) =>
  mocks.get.mock.calls
    .filter(([called]) => called === path)
    .map(([, options]) => (options as { params: { query: Record<string, unknown> } }).params.query);

beforeEach(async () => {
  vi.useFakeTimers({ now: NOW, toFake: ['Date'] });
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.del.mockResolvedValue({ response: { status: 204, ok: true } });
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

async function renderPanel(lists: Lists = {}) {
  answer(lists);
  render(<DoraPanel />);
  return screen.findByRole('list', { name: 'DORA metrics, Platform' });
}

describe('formatDuration', () => {
  it.each([
    [600, 'en', '10 minutes'],
    [5400, 'en', '1.5 hours'],
    [172_800, 'en', '2 days'],
    // French puts a no-break space between the number and the unit.
    [5400, 'fr', '1,5\u00a0heure'],
  ])('formats %d seconds in %s as %s', (seconds, language, expected) => {
    expect(formatDuration(seconds, language)).toBe(expected);
  });
});

describe('DoraPanel metrics', () => {
  it('shows the five figures of the last 28 days with their row counts', async () => {
    const figures = await renderPanel();
    expect(queriesOf(`${BASE}/overview`)).toEqual([
      { team: 'team-1', from: '2026-11-05', to: '2026-12-02' },
    ]);
    const figure = (name: RegExp) => within(figures).getByRole('button', { name });
    const text = (name: RegExp) => figure(name).textContent;
    expect(text(/Deployment frequency/)).toBe('Deployment frequency2.5 per week10 deployments');
    expect(text(/Lead time/)).toBe('Lead time for changes1.5 hours3 changes');
    expect(text(/Change failure rate/)).toBe('Change failure rate25%10 deployments');
    // A real zero is shown as such; only a null value is "no data".
    expect(text(/Rework rate/)).toBe('Rework rate0%10 deployments');
    expect(text(/Time to restore/)).toBe('Time to restoreNo data0 incidents');
  });

  it('waits for a full date instead of loading forever', async () => {
    await renderPanel();
    fireEvent.change(screen.getByLabelText('From'), { target: { value: '' } });
    expect(screen.queryByRole('list', { name: 'DORA metrics, Platform' })).toBeNull();
    expect(screen.queryByText('Loading the DORA metrics…')).toBeNull();
    expect(queriesOf(`${BASE}/overview`)).toHaveLength(1);
  });

  it('reloads for another period', async () => {
    await renderPanel();
    fireEvent.change(screen.getByLabelText('From'), { target: { value: '2026-10-01' } });
    await screen.findByRole('list', { name: 'DORA metrics, Platform' });
    expect(queriesOf(`${BASE}/overview`).at(-1)).toEqual({
      team: 'team-1',
      from: '2026-10-01',
      to: '2026-12-02',
    });
  });

  it('opens the deployments behind a figure, with their commits and a safe link', async () => {
    const figures = await renderPanel();
    await userEvent.click(within(figures).getByRole('button', { name: /Lead time/ }));
    expect(within(figures).getByRole('button', { name: /Lead time/ })).toHaveProperty(
      'ariaPressed',
      'true',
    );
    const rows = await screen.findByRole('table', { name: 'Deployments' });
    expect(queriesOf(`${BASE}/deployments`)).toEqual([
      { team: 'team-1', from: '2026-11-05', to: '2026-12-02' },
    ]);
    expect(within(rows).getByText('3f2a9c1')).toBeDefined();
    expect(within(rows).getByText('and 2 more')).toBeDefined();
    expect(within(rows).getByText('Failure')).toBeDefined();
    const link = within(rows).getByRole('link', { name: /run-42/ });
    expect(link.getAttribute('href')).toBe('https://ci.example.test/runs/42');
    expect(link.getAttribute('target')).toBe('_blank');
    expect(link.getAttribute('rel')).toBe('noopener noreferrer');
  });

  it('never links a url that is not https', async () => {
    const figures = await renderPanel({
      deployments: [{ ...deployment, url: 'javascript:alert(1)' }],
    });
    await userEvent.click(within(figures).getByRole('button', { name: /Deployment frequency/ }));
    const rows = await screen.findByRole('table', { name: 'Deployments' });
    expect(within(rows).queryByRole('link')).toBeNull();
    expect(within(rows).getByText('run-42')).toBeDefined();
  });

  it('opens the incidents behind time to restore', async () => {
    const figures = await renderPanel();
    await userEvent.click(within(figures).getByRole('button', { name: /Time to restore/ }));
    const rows = await screen.findByRole('table', { name: 'Resolved incidents' });
    expect(within(rows).getByRole('link', { name: /INC-7/ }).getAttribute('rel')).toBe(
      'noopener noreferrer',
    );
    expect(within(rows).getByText('3 hours')).toBeDefined();
    expect(screen.getByText('No incident open at the end of this period.')).toBeDefined();
  });

  it('shows the incidents still open apart from those the figure counts', async () => {
    const open: Incident = {
      ...incident,
      id: 'inc-2',
      externalId: 'INC-8',
      resolvedAt: null,
      url: null,
    };
    const figures = await renderPanel({ open: [open] });
    await userEvent.click(within(figures).getByRole('button', { name: /Time to restore/ }));
    const resolved = await screen.findByRole('table', { name: 'Resolved incidents' });
    expect(within(resolved).queryByText('INC-8')).toBeNull();
    const still = screen.getByRole('table', { name: 'Open at the end of the period' });
    expect(within(still).getByText('INC-8')).toBeDefined();
    expect(within(still).getByText('Open')).toBeDefined();
    expect(within(still).queryByText('INC-7')).toBeNull();
  });

  it('says when a figure has no rows', async () => {
    const figures = await renderPanel({ deployments: [] });
    await userEvent.click(within(figures).getByRole('button', { name: /Deployment frequency/ }));
    expect(await screen.findByText('No deployments in this period.')).toBeDefined();
  });

  it('reports a failed load and retries', async () => {
    answer({ overview: null });
    render(<DoraPanel />);
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Bosco is busy. Please try again in a moment.',
    );
    answer();
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await screen.findByRole('list', { name: 'DORA metrics, Platform' });
  });

  it('points to the teams page when there is no team', async () => {
    answer({ teams: [] });
    render(<DoraPanel />);
    const link = await screen.findByRole('link', { name: 'Create a team on the Teams page' });
    expect(link.getAttribute('href')).toBe('#teams');
  });

  it('speaks French', async () => {
    await i18n.changeLanguage('fr');
    answer();
    render(<DoraPanel />);
    const figures = await screen.findByRole('list', { name: 'Métriques DORA, Platform' });
    expect(
      within(figures).getByRole('button', { name: /Délai de restauration/ }).textContent,
    ).toContain('Aucune donnée');
  });
});

describe('DoraPanel tokens', () => {
  it('lists the tokens without their secret', async () => {
    await renderPanel();
    const list = await screen.findByRole('table', { name: 'Ingest tokens' });
    const row = within(list).getByRole('row', { name: /Deploy pipeline/ });
    expect(within(row).getByText('Never')).toBeDefined();
    expect(queriesOf(`${BASE}/tokens`)).toEqual([{ team: 'team-1' }]);
  });

  it('creates a token and shows it once, with a copyable curl command', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    await renderPanel();
    mocks.post.mockResolvedValue({
      data: { ...token, id: 'tok-2', label: 'Release', token: 'secret-token-value' },
      response: { status: 201, ok: true },
    });
    await userEvent.type(screen.getByLabelText('Label'), 'Release');
    await userEvent.click(screen.getByRole('button', { name: 'Create a token' }));

    expect(mocks.post).toHaveBeenCalledWith(`${BASE}/tokens`, {
      body: { teamId: 'team-1', label: 'Release' },
    });
    const created = await screen.findByRole('region', { name: 'New token: Release' });
    const curl = within(created).getByLabelText('curl command') as HTMLTextAreaElement;
    expect(curl.value).toContain('Authorization: Bearer secret-token-value');
    expect(curl.value).toContain(`${window.location.origin}/api/ingest/modules/dora/deployments`);
    const actions = within(created).getByLabelText('GitHub Actions step') as HTMLTextAreaElement;
    expect(actions.value).toContain('secrets.DORA_TOKEN');
    expect(actions.value).not.toContain('secret-token-value');

    await userEvent.click(within(created).getByRole('button', { name: 'Copy the curl command' }));
    expect(writeText).toHaveBeenCalledWith(curl.value);
    expect(await within(created).findByText('Copied.')).toBeDefined();

    await userEvent.click(within(created).getByRole('button', { name: 'Done' }));
    expect(screen.queryByRole('region', { name: 'New token: Release' })).toBeNull();
  });

  it('keeps focus in the confirm step when a revoke fails', async () => {
    await renderPanel();
    const list = await screen.findByRole('table', { name: 'Ingest tokens' });
    await userEvent.click(within(list).getByRole('button', { name: 'Revoke Deploy pipeline' }));
    mocks.del.mockResolvedValue({ response: { status: 503 } });
    await userEvent.click(screen.getByRole('button', { name: 'Revoke the token' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Bosco is busy. Please try again in a moment.',
    );
    expect(screen.getByRole('button', { name: 'Cancel' })).toBe(document.activeElement);
    // The same failure again still gives focus back.
    await userEvent.click(screen.getByRole('button', { name: 'Revoke the token' }));
    await vi.waitFor(() => expect(mocks.del).toHaveBeenCalledTimes(2));
    await vi.waitFor(() =>
      expect(screen.getByRole('button', { name: 'Cancel' })).toBe(document.activeElement),
    );
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('group', { name: /Revoke Deploy pipeline\?/ })).toBeNull();
  });

  it('treats a token already revoked as revoked', async () => {
    await renderPanel();
    const list = await screen.findByRole('table', { name: 'Ingest tokens' });
    await userEvent.click(within(list).getByRole('button', { name: 'Revoke Deploy pipeline' }));
    mocks.del.mockResolvedValue({ response: { status: 404 } });
    answer({ tokens: [] });
    await userEvent.click(screen.getByRole('button', { name: 'Revoke the token' }));
    expect(await screen.findByText('No token yet.')).toBeDefined();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('keeps the new team token list when a create of the old team ends late', async () => {
    const teams = [
      { id: 'team-1', name: 'Platform' },
      { id: 'team-2', name: 'Data' },
    ];
    answer({ teams });
    const base = mocks.get.getMockImplementation();
    mocks.get.mockImplementation((path, options) => {
      const team = (options as { params?: { query?: { team?: string } } })?.params?.query?.team;
      if (path === `${BASE}/tokens` && team === 'team-2') {
        return Promise.resolve(ok([{ ...token, id: 'tok-2', teamId: 'team-2', label: 'Data CI' }]));
      }
      return base?.(path, options) ?? Promise.reject(new Error('no answer'));
    });
    let finish: (value: Answer) => void = () => undefined;
    mocks.post.mockReturnValue(new Promise<Answer>((resolve) => (finish = resolve)));
    render(<DoraPanel />);
    await screen.findByRole('table', { name: 'Ingest tokens' });
    await userEvent.type(screen.getByLabelText('Label'), 'Late');
    await userEvent.click(screen.getByRole('button', { name: 'Create a token' }));
    await userEvent.selectOptions(screen.getByLabelText('Team'), 'team-2');
    expect(await screen.findByText('Data CI')).toBeDefined();
    finish({
      data: { id: 'tok-3', teamId: 'team-1', label: 'Late', secret: 's', createdAt: '2026-12-02' },
      response: { status: 201, ok: true },
    });
    // Let a late reload of the old team land, if the panel lets it.
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.getByText('Data CI')).toBeDefined();
    expect(screen.queryByText('Deploy pipeline')).toBeNull();
  });

  it('revokes a token only after confirmation', async () => {
    await renderPanel();
    const list = await screen.findByRole('table', { name: 'Ingest tokens' });
    await userEvent.click(within(list).getByRole('button', { name: 'Revoke Deploy pipeline' }));
    const confirm = screen.getByRole('group', { name: /Revoke Deploy pipeline\?/ });
    expect(within(confirm).getByRole('button', { name: 'Cancel' })).toBe(document.activeElement);
    await userEvent.click(within(confirm).getByRole('button', { name: 'Cancel' }));
    expect(mocks.del).not.toHaveBeenCalled();

    await userEvent.click(within(list).getByRole('button', { name: 'Revoke Deploy pipeline' }));
    answer({ tokens: [] });
    await userEvent.click(screen.getByRole('button', { name: 'Revoke the token' }));
    expect(mocks.del).toHaveBeenCalledWith(`${BASE}/tokens/{id}`, {
      params: { path: { id: 'tok-1' } },
    });
    expect(await screen.findByText('No token yet.')).toBeDefined();
  });
});
