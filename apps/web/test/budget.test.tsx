import BudgetPanel from '../src/budget/budget-panel';
import type { Expense, Licence, Overview, Position } from '../src/budget/budget-api';
import RenewalsCard from '../src/budget/renewals-card';
import { MAX_CENTS } from '../src/budget/row-section';
import { parseCents } from '../src/career/money';
import { i18n } from '../src/i18n';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Answer = { data?: unknown; error?: unknown; response: { status: number; ok?: boolean } };
type Call = (path: string, options?: unknown) => Promise<Answer>;

const mocks = vi.hoisted(() => ({
  get: vi.fn<Call>(),
  post: vi.fn<Call>(),
  put: vi.fn<Call>(),
  patch: vi.fn<Call>(),
  del: vi.fn<Call>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
    POST: mocks.post,
    PUT: mocks.put,
    PATCH: mocks.patch,
    DELETE: mocks.del,
  }),
}));

// Wednesday 2 December 2026, local time.
const NOW = new Date(2026, 11, 2, 10, 0);
const BASE = '/api/modules/budget';

const overview: Overview = {
  teamId: 'team-1',
  teamName: 'Platform',
  year: 2026,
  currency: 'EUR',
  members: 4,
  openPositions: 1,
  lines: [
    { line: 'headcount', allocatedCents: 10_000_000, usedCents: 6_000_000, leftCents: 4_000_000 },
    { line: 'licences', allocatedCents: 500_000, usedCents: 120_000, leftCents: 380_000 },
    { line: 'expenses', allocatedCents: 0, usedCents: 25_000, leftCents: -25_000 },
  ],
  total: { allocatedCents: 10_500_000, usedCents: 6_145_000, leftCents: 4_355_000 },
  expenseCategories: ['Hardware', 'Travel'],
};

const position: Position = {
  id: 'pos-1',
  teamId: 'team-1',
  title: 'Backend engineer',
  startsOn: '2026-03',
  yearlyCostCents: 6_000_000,
  state: 'open',
};

const licence: Licence = {
  id: 'lic-1',
  teamId: 'team-1',
  year: 2026,
  name: 'Design tool',
  vendor: 'Acme',
  seats: 5,
  unitCostCents: 2_000,
  billing: 'monthly',
  renewsOn: '2026-12-20',
  yearlyCostCents: 120_000,
};

const expense: Expense = {
  id: 'exp-1',
  teamId: 'team-1',
  spentOn: '2026-05-04',
  label: 'Offsite train',
  category: 'Travel',
  amountCents: 25_000,
};

const ok = (data?: unknown): Answer => ({ data, response: { status: 200, ok: true } });

interface Lists {
  overview?: Overview | null;
  positions?: Position[];
  licences?: Licence[];
  expenses?: Expense[];
  teams?: { id: string; name: string }[];
}

/** Answers each GET by its path; a null overview answers 503. */
function answer(lists: Lists = {}) {
  mocks.get.mockImplementation((path, options) => {
    if (path === '/api/teams') {
      return Promise.resolve(ok(lists.teams ?? [{ id: 'team-1', name: 'Platform' }]));
    }
    if (path === `${BASE}/overview`) {
      return Promise.resolve(
        lists.overview === null
          ? { response: { status: 503 } }
          : ok({
              ...(lists.overview ?? overview),
              year: (options as { params: { query: { year: number } } }).params.query.year,
            }),
      );
    }
    if (path === `${BASE}/positions`) return Promise.resolve(ok(lists.positions ?? [position]));
    if (path === `${BASE}/licences`) return Promise.resolve(ok(lists.licences ?? [licence]));
    if (path === `${BASE}/expenses`) return Promise.resolve(ok(lists.expenses ?? [expense]));
    return Promise.resolve({ response: { status: 404 } });
  });
}

const bodyOf = (mock: typeof mocks.post, call = 0) =>
  (mock.mock.calls[call]?.[1] as { body: unknown }).body;
const pathOf = (mock: typeof mocks.post, call = 0) => mock.mock.calls[call]?.[0];
const queryOf = (path: string) =>
  (
    mocks.get.mock.calls.find(([called]) => called === path)?.[1] as {
      params: { query: Record<string, unknown> };
    }
  ).params.query;

beforeEach(async () => {
  vi.useFakeTimers({ now: NOW, toFake: ['Date'] });
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.post.mockResolvedValue({ response: { status: 201, ok: true } });
  mocks.put.mockResolvedValue(ok());
  mocks.patch.mockResolvedValue(ok());
  mocks.del.mockResolvedValue({ response: { status: 204, ok: true } });
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

async function renderPanel(lists: Lists = {}, careerEnabled = true) {
  answer(lists);
  render(<BudgetPanel careerEnabled={careerEnabled} />);
  return screen.findByRole('table', { name: 'Budget 2026, Platform' });
}

const rowOf = (table: HTMLElement, name: string) =>
  within(table)
    .getAllByRole('row')
    .find((row) => within(row).queryByRole('rowheader', { name: new RegExp(name) })) as HTMLElement;

describe('BudgetPanel overview', () => {
  it('shows each line, the total and the headcount, for the current year', async () => {
    const table = await renderPanel();
    expect(queryOf(`${BASE}/overview`)).toEqual({ team: 'team-1', year: 2026 });

    const headcount = rowOf(table, 'Headcount');
    expect(within(headcount).getByText('4 members, 1 open position')).toBeDefined();
    expect(within(headcount).getByLabelText('Allocated, Headcount (EUR)')).toHaveProperty(
      'value',
      '100000.00',
    );
    expect(within(headcount).getByText('€60,000.00')).toBeDefined();
    expect(within(headcount).getByText('€40,000.00')).toBeDefined();
    expect(within(rowOf(table, 'Expenses')).getByText('-€250.00')).toBeDefined();

    const total = rowOf(table, 'Total');
    expect(within(total).getByText('€105,000.00')).toBeDefined();
    expect(within(total).getByText('€61,450.00')).toBeDefined();
    expect(within(total).getByText('€43,550.00')).toBeDefined();
  });

  it('links the training line to career, with no amount', async () => {
    const table = await renderPanel();
    const training = rowOf(table, 'Training');
    const link = within(training).getByRole('link', { name: /Teams page/ });
    expect(link.getAttribute('href')).toBe('#teams');
    expect(within(training).queryByText(/€/)).toBeNull();
  });

  it('says so when career is off, and links nowhere', async () => {
    const table = await renderPanel({}, false);
    const training = rowOf(table, 'Training');
    expect(within(training).queryByRole('link')).toBeNull();
    expect(within(training).getByText(/career module/)).toBeDefined();
  });

  it('saves an allocation in cents, then reloads the overview', async () => {
    const table = await renderPanel();
    const licences = rowOf(table, 'Licences');
    const field = within(licences).getByLabelText('Allocated, Licences (EUR)');
    await userEvent.clear(field);
    await userEvent.type(field, '7 500,50');
    // The server's answer after the save: the new allocation, and what is left of it.
    answer({
      overview: {
        ...overview,
        lines: overview.lines.map((each) =>
          each.line === 'licences'
            ? { ...each, allocatedCents: 750_050, leftCents: 630_050 }
            : each,
        ),
      },
    });
    await userEvent.click(within(licences).getByRole('button', { name: 'Save Licences' }));

    expect(bodyOf(mocks.put)).toEqual({
      teamId: 'team-1',
      year: 2026,
      line: 'licences',
      allocatedCents: 750_050,
    });
    expect(await screen.findByText('Allocation saved.')).toBeDefined();
    expect(await within(rowOf(table, 'Licences')).findByText('€6,300.50')).toBeDefined();
    expect(
      within(rowOf(table, 'Licences')).getByLabelText('Allocated, Licences (EUR)'),
    ).toHaveProperty('value', '7500.50');
  });

  it('shows the selection on screen when a write started for another one lands', async () => {
    let settle: (answer: Answer) => void = () => undefined;
    mocks.del.mockReturnValueOnce(new Promise<Answer>((resolve) => (settle = resolve)));
    await renderPanel();
    const section = await screen.findByRole('region', { name: 'Open positions' });
    await userEvent.click(
      await within(section).findByRole('button', { name: 'Delete Backend engineer' }),
    );
    await userEvent.selectOptions(screen.getByLabelText('Year'), '2027');
    await screen.findByRole('table', { name: 'Budget 2027, Platform' });
    settle({ response: { status: 204, ok: true } });
    // The late write's reloads ask for the selection on screen, never the old one.
    for (let tick = 0; tick < 3; tick += 1) await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByRole('table', { name: 'Budget 2026, Platform' })).toBeNull();
    expect(screen.getByRole('table', { name: 'Budget 2027, Platform' })).toBeDefined();
  });

  it('refuses an amount it cannot read', async () => {
    const table = await renderPanel();
    const expenses = rowOf(table, 'Expenses');
    const field = within(expenses).getByLabelText('Allocated, Expenses (EUR)');
    await userEvent.clear(field);
    await userEvent.type(field, 'lots');
    await userEvent.click(within(expenses).getByRole('button', { name: 'Save Expenses' }));
    expect(screen.getByText(/Enter an amount/)).toBeDefined();
    expect(mocks.put).not.toHaveBeenCalled();
  });

  it('reloads for another year', async () => {
    await renderPanel();
    await userEvent.selectOptions(screen.getByLabelText('Year'), '2027');
    await screen.findByRole('table', { name: 'Budget 2027, Platform' });
    const years = mocks.get.mock.calls
      .filter(([path]) => path === `${BASE}/overview`)
      .map(([, options]) => (options as { params: { query: { year: number } } }).params.query.year);
    expect(years).toContain(2027);
  });

  it('shows the failure with a retry', async () => {
    answer({ overview: null });
    render(<BudgetPanel careerEnabled />);
    expect(await screen.findByText(/Bosco is busy/)).toBeDefined();
    answer();
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('table', { name: 'Budget 2026, Platform' })).toBeDefined();
  });

  it('points to the Teams page when the manager owns no team', async () => {
    answer({ teams: [] });
    render(<BudgetPanel careerEnabled />);
    const link = await screen.findByRole('link', { name: /Create a team/ });
    expect(link.getAttribute('href')).toBe('#teams');
    expect(mocks.get).not.toHaveBeenCalledWith(`${BASE}/overview`, expect.anything());
  });
});

describe('BudgetPanel rows', () => {
  it('opens the positions a figure sums, and adds, edits and deletes one', async () => {
    const table = await renderPanel();
    await userEvent.click(
      within(rowOf(table, 'Headcount')).getByRole('button', { name: /show the Headcount rows/ }),
    );
    const section = await screen.findByRole('region', { name: 'Open positions' });
    expect(await within(section).findByText('Backend engineer')).toBeDefined();
    expect(within(section).getByText('Open')).toBeDefined();

    await userEvent.click(within(section).getByRole('button', { name: 'Add a position' }));
    const form = within(section).getByRole('form', { name: 'New position' });
    await userEvent.type(within(form).getByLabelText('Title'), 'Data analyst');
    fireEvent.change(within(form).getByLabelText('Start month'), {
      target: { value: '2026-09' },
    });
    await userEvent.type(within(form).getByLabelText('Yearly cost estimate (EUR)'), '55000');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    expect(pathOf(mocks.post)).toBe(`${BASE}/positions`);
    expect(bodyOf(mocks.post)).toEqual({
      teamId: 'team-1',
      title: 'Data analyst',
      startsOn: '2026-09',
      yearlyCostCents: 5_500_000,
      state: 'open',
    });

    await userEvent.click(
      await within(section).findByRole('button', { name: 'Edit Backend engineer' }),
    );
    const edit = within(section).getByRole('form', { name: 'Edit position' });
    await userEvent.selectOptions(within(edit).getByLabelText('State'), 'filled');
    await userEvent.click(within(edit).getByRole('button', { name: 'Save' }));
    expect(pathOf(mocks.patch)).toBe(`${BASE}/positions/{id}`);
    expect(bodyOf(mocks.patch)).toEqual({
      title: 'Backend engineer',
      startsOn: '2026-03',
      yearlyCostCents: 6_000_000,
      state: 'filled',
    });

    await userEvent.click(
      await within(section).findByRole('button', { name: 'Delete Backend engineer' }),
    );
    expect(mocks.del.mock.calls[0]).toEqual([
      `${BASE}/positions/{id}`,
      { params: { path: { id: 'pos-1' } } },
    ]);
  });

  it('adds, edits and deletes a licence, showing its yearly cost', async () => {
    const table = await renderPanel();
    await userEvent.click(
      within(rowOf(table, 'Licences')).getByRole('button', { name: /show the Licences rows/ }),
    );
    const section = await screen.findByRole('region', { name: 'Licences' });
    const row = (await within(section).findByText('Design tool')).closest('tr') as HTMLElement;
    expect(within(row).getByText('€1,200.00')).toBeDefined();
    expect(within(row).getByText('Monthly')).toBeDefined();

    await userEvent.click(within(section).getByRole('button', { name: 'Add a licence' }));
    const form = within(section).getByRole('form', { name: 'New licence' });
    await userEvent.type(within(form).getByLabelText('Name'), 'Chat');
    await userEvent.type(within(form).getByLabelText('Seats'), '10');
    await userEvent.type(within(form).getByLabelText('Unit cost (EUR)'), '96');
    await userEvent.selectOptions(within(form).getByLabelText('Billing'), 'yearly');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    expect(bodyOf(mocks.post)).toEqual({
      teamId: 'team-1',
      year: 2026,
      name: 'Chat',
      vendor: '',
      seats: 10,
      unitCostCents: 9_600,
      billing: 'yearly',
      renewsOn: null,
    });

    await userEvent.click(await within(section).findByRole('button', { name: 'Edit Design tool' }));
    const edit = within(section).getByRole('form', { name: 'Edit licence' });
    fireEvent.change(within(edit).getByLabelText('Renews on (optional)'), {
      target: { value: '' },
    });
    await userEvent.click(within(edit).getByRole('button', { name: 'Save' }));
    expect(bodyOf(mocks.patch)).toEqual({
      year: 2026,
      name: 'Design tool',
      vendor: 'Acme',
      seats: 5,
      unitCostCents: 2_000,
      billing: 'monthly',
      renewsOn: null,
    });

    await userEvent.click(
      await within(section).findByRole('button', { name: 'Delete Design tool' }),
    );
    expect(pathOf(mocks.del)).toBe(`${BASE}/licences/{id}`);
  });

  it('adds, edits and deletes an expense, suggesting earlier categories', async () => {
    const table = await renderPanel();
    await userEvent.click(
      within(rowOf(table, 'Expenses')).getByRole('button', { name: /show the Expenses rows/ }),
    );
    const section = await screen.findByRole('region', { name: 'Expenses' });
    expect(await within(section).findByText('Offsite train')).toBeDefined();

    await userEvent.click(within(section).getByRole('button', { name: 'Add an expense' }));
    const form = within(section).getByRole('form', { name: 'New expense' });
    const category = within(form).getByLabelText('Category (optional)');
    const list = document.getElementById(category.getAttribute('list') ?? '');
    const suggested = Array.from(list?.querySelectorAll('option') ?? []).map((each) => each.value);
    expect(suggested).toEqual(['Hardware', 'Travel']);

    fireEvent.change(within(form).getByLabelText('Date'), { target: { value: '2026-06-01' } });
    await userEvent.type(within(form).getByLabelText('Label'), 'Keyboards');
    await userEvent.type(category, 'Hardware');
    await userEvent.type(within(form).getByLabelText('Amount (EUR)'), '320.5');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    expect(bodyOf(mocks.post)).toEqual({
      teamId: 'team-1',
      spentOn: '2026-06-01',
      label: 'Keyboards',
      category: 'Hardware',
      amountCents: 32_050,
    });

    await userEvent.click(
      await within(section).findByRole('button', { name: 'Edit Offsite train' }),
    );
    const edit = within(section).getByRole('form', { name: 'Edit expense' });
    await userEvent.clear(within(edit).getByLabelText('Amount (EUR)'));
    await userEvent.type(within(edit).getByLabelText('Amount (EUR)'), '300');
    await userEvent.click(within(edit).getByRole('button', { name: 'Save' }));
    expect(bodyOf(mocks.patch)).toEqual({
      spentOn: '2026-05-04',
      label: 'Offsite train',
      category: 'Travel',
      amountCents: 30_000,
    });

    await userEvent.click(
      await within(section).findByRole('button', { name: 'Delete Offsite train' }),
    );
    expect(pathOf(mocks.del)).toBe(`${BASE}/expenses/{id}`);
  });

  it('refuses a blank amount, and bounds a renewal day to the API years', async () => {
    await renderPanel();
    const table = await screen.findByRole('table', { name: 'Budget 2026, Platform' });
    await userEvent.click(
      within(rowOf(table, 'Licences')).getByRole('button', { name: /show the Licences rows/ }),
    );
    const section = await screen.findByRole('region', { name: 'Licences' });
    await userEvent.click(within(section).getByRole('button', { name: 'Add a licence' }));
    const form = within(section).getByRole('form', { name: 'New licence' });
    const renewsOn = within(form).getByLabelText('Renews on (optional)');
    expect([renewsOn.getAttribute('min'), renewsOn.getAttribute('max')]).toEqual([
      '2000-01-01',
      '2100-12-31',
    ]);
    await userEvent.type(within(form).getByLabelText('Name'), 'Chat');
    await userEvent.type(within(form).getByLabelText('Seats'), '10');
    await userEvent.type(within(form).getByLabelText('Unit cost (EUR)'), '   ');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    expect(within(form).getByText(/Enter an amount/)).toBeDefined();
    expect(mocks.post).not.toHaveBeenCalled();
  });

  it('sends one write per click while one is pending, keeping an open form', async () => {
    let settle: (answer: Answer) => void = () => undefined;
    mocks.del.mockReturnValueOnce(new Promise<Answer>((resolve) => (settle = resolve)));
    await renderPanel({ positions: [position, { ...position, id: 'pos-2', title: 'Tester' }] });
    const section = await screen.findByRole('region', { name: 'Open positions' });
    await userEvent.click(await within(section).findByRole('button', { name: 'Add a position' }));
    const remove = within(section).getByRole('button', { name: 'Delete Backend engineer' });
    await userEvent.click(remove);
    await userEvent.click(remove);
    expect(mocks.del).toHaveBeenCalledTimes(1);
    settle({ response: { status: 204, ok: true } });
    await within(section).findByRole('button', { name: 'Delete Tester' });
    expect(within(section).getByRole('form', { name: 'New position' })).toBeDefined();
  });

  it('shows an empty list, a refused write and a failed list', async () => {
    await renderPanel({ positions: [] });
    const section = await screen.findByRole('region', { name: 'Open positions' });
    expect(await within(section).findByText('No position for 2026 yet.')).toBeDefined();

    mocks.post.mockResolvedValueOnce({ response: { status: 400 } });
    await userEvent.click(within(section).getByRole('button', { name: 'Add a position' }));
    const form = within(section).getByRole('form', { name: 'New position' });
    await userEvent.type(within(form).getByLabelText('Title'), 'Analyst');
    fireEvent.change(within(form).getByLabelText('Start month'), {
      target: { value: '2026-09' },
    });
    await userEvent.type(within(form).getByLabelText('Yearly cost estimate (EUR)'), '1');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    expect(await within(section).findByText(/Check the fields/)).toBeDefined();
    await userEvent.click(within(form).getByRole('button', { name: 'Cancel' }));
    expect(within(section).queryByRole('form')).toBeNull();

    cleanup();
    answer();
    mocks.get.mockImplementation((path) =>
      path === `${BASE}/positions`
        ? Promise.resolve({ response: { status: 503 } })
        : path === '/api/teams'
          ? Promise.resolve(ok([{ id: 'team-1', name: 'Platform' }]))
          : Promise.resolve(ok(overview)),
    );
    render(<BudgetPanel careerEnabled />);
    const failed = await screen.findByRole('region', { name: 'Open positions' });
    expect(await within(failed).findByText(/Bosco is busy/)).toBeDefined();
  });
});

describe('RenewalsCard', () => {
  it('asks for the next 30 days and names each licence, team and day', async () => {
    answer({ licences: [licence] });
    render(<RenewalsCard />);
    const card = await screen.findByRole('region', { name: 'Licences to renew' });
    expect(queryOf(`${BASE}/licences`)).toEqual({
      renewingFrom: '2026-12-02',
      renewingTo: '2027-01-01',
    });
    const link = await within(card).findByRole('link', {
      name: 'Design tool (Platform) renews on Dec 20, 2026',
    });
    expect(link.getAttribute('href')).toBe('#budget');
  });

  it('says nothing renews, and shows a failure with a retry', async () => {
    mocks.get.mockResolvedValue({ response: { status: 503 } });
    render(<RenewalsCard />);
    expect(await screen.findByText(/could not load the licences/)).toBeDefined();
    answer({ licences: [] });
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('No licence renews in the next 30 days.')).toBeDefined();
  });
});

describe('budget amounts', () => {
  it('reads amounts up to the API bound, past the career one', () => {
    expect(parseCents('20000000')).toBeNaN();
    expect(parseCents('20000000', MAX_CENTS)).toBe(2_000_000_000);
    expect(parseCents('9999999999.99', MAX_CENTS)).toBe(MAX_CENTS);
    expect(parseCents('10000000000', MAX_CENTS)).toBeNaN();
  });
});
