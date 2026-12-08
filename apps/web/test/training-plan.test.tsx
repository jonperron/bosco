import { parseCents } from '../src/career/money';
import TeamBudget from '../src/career/team-budget';
import TrainingTab from '../src/career/training-tab';
import { i18n } from '../src/i18n';
import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}
interface Options {
  params?: { path?: Record<string, string | number> };
  body?: unknown;
}

const SAM = '00000000-0000-4000-8000-000000000011';
const MY_TEAM = '00000000-0000-4000-8000-000000000501';
const OTHER_TEAM = '00000000-0000-4000-8000-000000000502';
const PATH_ID = '00000000-0000-4000-8000-000000000601';
const LEVEL_1 = '00000000-0000-4000-8000-000000000611';
const LEVEL_2 = '00000000-0000-4000-8000-000000000612';
const TESTING = '00000000-0000-4000-8000-000000000621';
const COURSE = '00000000-0000-4000-8000-000000000701';
const TALK = '00000000-0000-4000-8000-000000000702';
const LOCKED = '00000000-0000-4000-8000-000000000703';
const YEAR = new Date().getFullYear();

const ITEMS = '/api/modules/career/people/{personId}/training-items';
const ITEM = '/api/modules/career/people/{personId}/training-items/{id}';
const SKILLS = '/api/modules/career/people/{personId}/skills';
const PLACEMENT = '/api/modules/career/people/{personId}/placement';
const PATHS = '/api/modules/career/career-paths';
const PATH = '/api/modules/career/career-paths/{pathId}';
const BUDGET = '/api/modules/career/teams/{teamId}/budgets/{year}';

const edited = { editedAt: '2026-11-01T10:00:00.000Z', editedBy: null };
const item = (id: string, extra: object = {}) => ({
  id,
  year: YEAR,
  title: 'Testing course',
  type: 'course',
  competencyId: TESTING,
  whenText: 'March',
  costCents: 120000,
  budgetTeamId: MY_TEAM,
  status: 'planned',
  draft: false,
  ...extra,
});
const budget = (teamId: string, extra: object = {}) => ({
  teamId,
  year: YEAR,
  currency: 'EUR',
  allocatedCents: 500000,
  spentCents: 80000,
  plannedCents: 120000,
  ...extra,
});

function ok(data: unknown, status = 200): Result {
  return { data, response: { status, ok: true } };
}
function failed(status: number, code?: string): Result {
  return { error: code === undefined ? {} : { code }, response: { status, ok: false } };
}

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
  put: vi.fn(),
  del: vi.fn(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
    POST: mocks.post,
    PUT: mocks.put,
    DELETE: mocks.del,
  }),
}));

/** What GET answers, per path, or per team id for a budget. */
let answers: Record<string, Result> = {};

function serve(extra: Record<string, Result> = {}) {
  answers = {
    [ITEMS]: ok([
      item(COURSE),
      item(TALK, {
        title: 'Conference talk',
        type: 'conference',
        status: 'done',
        costCents: 80000,
      }),
    ]),
    [SKILLS]: ok([{ competencyId: TESTING, nowLevel: 2, targetLevel: 4, draft: false }]),
    [PLACEMENT]: ok({
      pathId: PATH_ID,
      currentLevelId: LEVEL_1,
      targetLevelId: LEVEL_2,
      targetDate: null,
    }),
    [PATHS]: ok([{ id: PATH_ID, name: 'Engineering', levelCount: 2, ...edited }]),
    [PATH]: ok({
      id: PATH_ID,
      name: 'Engineering',
      levels: [
        { id: LEVEL_1, name: 'Engineer', ...edited },
        { id: LEVEL_2, name: 'Senior engineer', ...edited },
      ],
      competencies: [{ id: TESTING, name: 'Testing', hint: '', ...edited }],
      cells: [],
      ...edited,
    }),
    '/api/teams': ok([{ id: MY_TEAM, name: 'Platform' }]),
    [MY_TEAM]: ok(budget(MY_TEAM)),
    [OTHER_TEAM]: failed(404, 'team_not_found'),
    ...extra,
  };
}

async function renderTab() {
  const user = userEvent.setup();
  render(<TrainingTab personId={SAM} name="Sam Doe" />);
  await waitFor(() => expect(screen.queryByText('Loading the training plan…')).toBeNull());
  return user;
}

/** The label of the option a select shows. */
const selectedText = (element: HTMLElement) =>
  element instanceof HTMLSelectElement ? element.selectedOptions[0]?.textContent : null;

const table = () => screen.getByRole('table', { name: 'Planned learning' });

describe('TrainingTab', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
    for (const mock of Object.values(mocks)) mock.mockReset();
    serve();
    mocks.get.mockImplementation((path: string, options?: Options) => {
      const key = path === BUDGET ? String(options?.params?.path?.['teamId']) : path;
      return Promise.resolve(answers[key] ?? failed(404));
    });
    mocks.post.mockResolvedValue(ok(item(COURSE), 201));
    mocks.put.mockResolvedValue(ok(item(COURSE)));
    mocks.del.mockResolvedValue({ response: { status: 204, ok: true } });
  });

  afterEach(cleanup);

  it('shows the items with their type, status and cost in the install currency', async () => {
    await renderTab();
    const row = within(table()).getByRole('row', { name: /Testing course/ });
    expect(row.textContent).toContain('Course');
    expect(row.textContent).toContain('Planned');
    expect(row.textContent).toContain('€1,200.00');
    expect(row.textContent).toContain(`March (${YEAR})`);
    expect(row.textContent).toContain('Testing');
  });

  it("shows the charged team's totals for the year, read only", async () => {
    await renderTab();
    const pools = screen.getByRole('region', { name: `Budget for ${YEAR}` });
    expect(pools.textContent).toContain('Platform');
    expect(pools.textContent).toContain('Allocated€5,000.00');
    expect(pools.textContent).toContain('Spent€800.00');
    expect(pools.textContent).toContain('Planned€1,200.00');
    // The allocated amount is set on the team, by its manager: never from a person's plan.
    expect(within(pools).queryByRole('form')).toBeNull();
    expect(within(pools).queryByRole('textbox')).toBeNull();
  });

  it("says another manager's pool is not yours instead of showing its totals", async () => {
    serve({ [ITEMS]: ok([item(LOCKED, { budgetTeamId: OTHER_TEAM })]) });
    await renderTab();
    const pools = screen.getByRole('region', { name: `Budget for ${YEAR}` });
    expect(pools.textContent).toContain("Another manager's team");
    expect(pools.textContent).toContain('This pool belongs to a team that is not yours');
    expect(pools.textContent).not.toContain('Allocated');
  });

  it('filters the items by status', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: 'Done' }));
    expect(screen.getByRole('button', { name: 'Done' })).toHaveProperty('ariaPressed', 'true');
    expect(within(table()).queryByText('Testing course')).toBeNull();
    expect(within(table()).getByText('Conference talk')).toBeTruthy();
    await user.click(screen.getByRole('button', { name: 'In progress' }));
    expect(screen.getByText('No training item here yet.')).toBeTruthy();
  });

  it('adds an item, with the cost in cents and the team pool picked', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: '+ Add' }));
    const form = screen.getByRole('form', { name: 'Add a training item' });
    await user.type(within(form).getByLabelText('Item'), 'Pairing weeks');
    await user.selectOptions(within(form).getByLabelText('Type'), 'Mentoring');
    await user.type(within(form).getByLabelText('Cost'), '1 200,50');
    await user.selectOptions(within(form).getByLabelText('Team pool charged'), 'Platform');
    await user.click(within(form).getByRole('button', { name: 'Add' }));
    await waitFor(() => expect(mocks.post).toHaveBeenCalled());
    expect(mocks.post).toHaveBeenCalledWith(ITEMS, {
      params: { path: { personId: SAM } },
      body: {
        year: YEAR,
        title: 'Pairing weeks',
        type: 'mentoring',
        competencyId: null,
        whenText: '',
        costCents: 120050,
        budgetTeamId: MY_TEAM,
        status: 'planned',
        draft: false,
      },
    });
    await waitFor(() =>
      expect(screen.queryByRole('form', { name: 'Add a training item' })).toBeNull(),
    );
  });

  it('refuses an amount it cannot read, before any request', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: '+ Add' }));
    const form = screen.getByRole('form', { name: 'Add a training item' });
    await user.type(within(form).getByLabelText('Item'), 'Book');
    await user.type(within(form).getByLabelText('Cost'), '12,345');
    await user.click(within(form).getByRole('button', { name: 'Add' }));
    expect(within(form).getByRole('alert').textContent).toContain('Type an amount such as 1200');
    expect(mocks.post).not.toHaveBeenCalled();
  });

  it('explains the charge lock when an edit of a locked item is refused', async () => {
    serve({ [ITEMS]: ok([item(LOCKED, { budgetTeamId: OTHER_TEAM, status: 'done' })]) });
    mocks.put.mockResolvedValue(failed(409, 'training_charge_locked'));
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: 'Edit: Testing course' }));
    const form = screen.getByRole('form', { name: 'Edit the training item' });
    // The stored pool is not mine: the form keeps it, and sends no team.
    expect(selectedText(within(form).getByLabelText('Team pool charged'))).toBe(
      'Keep the current team pool',
    );
    await user.selectOptions(within(form).getByLabelText('Status'), 'Planned');
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    expect((await within(form).findByRole('alert')).textContent).toContain(
      "charged to another manager's team pool",
    );
    expect(mocks.put.mock.calls[0]?.[1]).not.toHaveProperty('body.budgetTeamId');
  });

  it('explains the charge lock when removing a spent item is refused', async () => {
    serve({ [ITEMS]: ok([item(LOCKED, { budgetTeamId: OTHER_TEAM, status: 'done' })]) });
    mocks.del.mockResolvedValue(failed(409, 'training_charge_locked'));
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: 'Remove: Testing course' }));
    expect((await screen.findByRole('alert')).textContent).toContain('money spent stays');
    expect(mocks.del).toHaveBeenCalledWith(ITEM, {
      params: { path: { personId: SAM, id: LOCKED } },
    });
  });

  it('confirms a draft item, keeping every other field', async () => {
    serve({ [ITEMS]: ok([item(COURSE, { draft: true })]) });
    const user = await renderTab();
    expect(within(table()).getByRole('row', { name: /Testing course · draft/ })).toBeTruthy();
    await user.click(screen.getByRole('button', { name: 'Confirm the draft: Testing course' }));
    await waitFor(() => expect(mocks.put).toHaveBeenCalled());
    expect(mocks.put).toHaveBeenCalledWith(ITEM, {
      params: { path: { personId: SAM, id: COURSE } },
      body: {
        year: YEAR,
        title: 'Testing course',
        type: 'course',
        competencyId: TESTING,
        whenText: 'March',
        costCents: 120000,
        status: 'planned',
        draft: false,
      },
    });
  });

  it('shows the path and the skills to grow', async () => {
    await renderTab();
    const skills = screen.getByRole('region', { name: 'Skills to grow' });
    expect(skills.textContent).toContain(
      'Path: Engineering · level Engineer · goal Senior engineer',
    );
    const list = within(skills).getByRole('list');
    expect(list.textContent).toContain('Testing: ●●○○○ level 2 to 4');
  });

  it('saves a skill to grow and says so', async () => {
    mocks.put.mockResolvedValue(
      ok({ competencyId: TESTING, nowLevel: 3, targetLevel: 5, draft: false }),
    );
    const user = await renderTab();
    const form = screen.getByRole('form', { name: 'Add or update a skill to grow' });
    await user.selectOptions(within(form).getByLabelText('Competency'), 'Testing');
    await user.selectOptions(within(form).getByLabelText('Level now'), '3');
    await user.selectOptions(within(form).getByLabelText('Target level'), '5');
    await user.click(within(form).getByRole('button', { name: 'Save the skill' }));
    expect(await screen.findByText('Skill saved.')).toBeTruthy();
    expect(mocks.put).toHaveBeenCalledWith(SKILLS + '/{competencyId}', {
      params: { path: { personId: SAM, competencyId: TESTING } },
      body: { nowLevel: 3, targetLevel: 5, draft: false },
    });
  });

  it('removes a skill to grow and says so', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: 'Remove the skill: Testing' }));
    expect(await screen.findByText('Skill removed.')).toBeTruthy();
    expect(mocks.del).toHaveBeenCalledWith(SKILLS + '/{competencyId}', {
      params: { path: { personId: SAM, competencyId: TESTING } },
    });
  });

  it('speaks French, amounts included', async () => {
    await i18n.changeLanguage('fr');
    render(<TrainingTab personId={SAM} name="Sam Doe" />);
    const row = await screen.findByRole('row', { name: /Testing course/ });
    expect(row.textContent).toContain('Cours');
    expect(row.textContent).toContain('Prévue');
    expect(row.textContent?.replace(/\s/g, ' ')).toContain('1 200,00 €');
    const locked = 'Cette formation est imputée à l’enveloppe d’équipe d’un autre manager';
    expect(i18n.t('career.problem.training_charge_locked')).toContain(locked);
  });

  it('offers a path when the person is on none, and the empty states', async () => {
    serve({
      [ITEMS]: ok([]),
      [SKILLS]: ok([]),
      [PLACEMENT]: failed(404, 'placement_not_found'),
    });
    const user = await renderTab();
    expect(screen.getByText('Sam Doe is on no career path yet.')).toBeTruthy();
    expect(screen.getByText('No skill to grow yet.')).toBeTruthy();
    expect(screen.getByText(`No cost is charged to a team pool in ${YEAR}.`)).toBeTruthy();
    expect(screen.getByText('No training item here yet.')).toBeTruthy();
    const form = screen.getByRole('form', { name: 'Career path' });
    await waitFor(() =>
      expect(within(form).getByLabelText('Level now')).toHaveProperty('disabled', false),
    );
    await user.selectOptions(within(form).getByLabelText('Level now'), 'Engineer');
    await user.click(within(form).getByRole('button', { name: 'Save the path' }));
    await waitFor(() =>
      expect(mocks.put).toHaveBeenCalledWith(PLACEMENT, {
        params: { path: { personId: SAM } },
        body: { pathId: PATH_ID, currentLevelId: LEVEL_1, targetLevelId: null, targetDate: null },
      }),
    );
  });

  it('reports a failed load and loads again on retry', async () => {
    serve({ [ITEMS]: failed(500) });
    const user = await renderTab();
    expect(screen.getByRole('alert').textContent).toContain('Something went wrong');
    serve();
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('table', { name: 'Planned learning' })).toBeTruthy();
  });

  it('reports a person no longer managed', async () => {
    serve({ [ITEMS]: failed(404, 'person_not_managed') });
    await renderTab();
    expect(screen.getByRole('alert').textContent).toContain('not among the people you manage');
  });
});

describe('TeamBudget', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
    for (const mock of Object.values(mocks)) mock.mockReset();
    serve();
    mocks.get.mockImplementation((_path: string, options?: Options) =>
      Promise.resolve(answers[String(options?.params?.path?.['teamId'])] ?? failed(404)),
    );
  });

  afterEach(cleanup);

  it("shows the team's totals and saves the allocated amount in cents", async () => {
    mocks.put.mockResolvedValue(ok(budget(MY_TEAM, { allocatedCents: 650000 })));
    const user = userEvent.setup();
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    const field = await screen.findByLabelText('Allocated (EUR)');
    expect(field).toHaveProperty('value', '5000.00');
    expect(screen.getByText('€800.00')).toBeTruthy();
    await user.clear(field);
    await user.type(field, '6500');
    await user.click(screen.getByRole('button', { name: 'Save the budget' }));
    expect(await screen.findByText('Budget saved.')).toBeTruthy();
    expect(mocks.put).toHaveBeenCalledWith(BUDGET, {
      params: { path: { teamId: MY_TEAM, year: YEAR } },
      body: { allocatedCents: 650000 },
    });
    expect(screen.getByText('€6,500.00')).toBeTruthy();
  });

  it('moves to the next year', async () => {
    const user = userEvent.setup();
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    await screen.findByLabelText('Allocated (EUR)');
    await user.click(screen.getByRole('button', { name: 'Next year' }));
    expect(
      await screen.findByRole('heading', { name: `Training budget · ${YEAR + 1}` }),
    ).toBeTruthy();
    expect(mocks.get).toHaveBeenLastCalledWith(BUDGET, {
      params: { path: { teamId: MY_TEAM, year: YEAR + 1 } },
    });
  });

  it('moves to the previous year', async () => {
    const user = userEvent.setup();
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    await screen.findByLabelText('Allocated (EUR)');
    await user.click(screen.getByRole('button', { name: 'Previous year' }));
    expect(
      await screen.findByRole('heading', { name: `Training budget · ${YEAR - 1}` }),
    ).toBeTruthy();
    expect(mocks.get).toHaveBeenLastCalledWith(BUDGET, {
      params: { path: { teamId: MY_TEAM, year: YEAR - 1 } },
    });
  });

  it('drops a save that answers after the year changed', async () => {
    let answerSave: (result: Result) => void = () => {};
    mocks.put.mockReturnValue(
      new Promise<Result>((resolve) => {
        answerSave = resolve;
      }),
    );
    const user = userEvent.setup();
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    const field = await screen.findByLabelText('Allocated (EUR)');
    await user.clear(field);
    await user.type(field, '6500');
    await user.click(screen.getByRole('button', { name: 'Save the budget' }));
    await user.click(screen.getByRole('button', { name: 'Next year' }));
    await screen.findByRole('heading', { name: `Training budget · ${YEAR + 1}` });
    await waitFor(() => {
      expect(screen.getByLabelText('Allocated (EUR)')).toHaveProperty('value', '5000.00');
    });
    await act(async () => {
      answerSave(ok(budget(MY_TEAM, { allocatedCents: 650000 })));
      await Promise.resolve();
    });
    expect(screen.getByLabelText('Allocated (EUR)')).toHaveProperty('value', '5000.00');
    expect(screen.queryByText('€6,500.00')).toBeNull();
    expect(screen.queryByText('Budget saved.')).toBeNull();
  });

  it("names the team's pool, shows three tiles and their source", async () => {
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    await screen.findByLabelText('Allocated (EUR)');
    expect(screen.getByRole('heading', { name: `Training budget · ${YEAR}` })).toBeTruthy();
    expect(screen.getByText('Platform team pool')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Previous year' })).toBeTruthy();
    expect(screen.getAllByRole('term').map((term) => term.textContent)).toEqual([
      'Allocated',
      'Spent',
      'Planned',
    ]);
    expect(screen.getAllByRole('definition').map((value) => value.textContent)).toEqual([
      '€5,000.00',
      '€800.00',
      '€1,200.00',
    ]);
    expect(
      screen.getByText('Source: the training items charged to this team for the year.'),
    ).toBeTruthy();
    expect(screen.queryByText(/exceed the allocation/)).toBeNull();
  });

  it('warns when spent and planned costs exceed the allocation', async () => {
    answers[MY_TEAM] = ok(budget(MY_TEAM, { allocatedCents: 150000 }));
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    expect(
      await screen.findByText('Spent and planned costs exceed the allocation by €500.00.'),
    ).toBeTruthy();
  });

  it('does not warn when the costs use the whole allocation', async () => {
    answers[MY_TEAM] = ok(budget(MY_TEAM, { allocatedCents: 200000 }));
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    await screen.findByLabelText('Allocated (EUR)');
    expect(screen.queryByText(/exceed the allocation/)).toBeNull();
  });

  it('does not warn while no amount is allocated', async () => {
    answers[MY_TEAM] = ok(budget(MY_TEAM, { allocatedCents: null }));
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    await screen.findByText('Not set');
    expect(screen.queryByText(/exceed the allocation/)).toBeNull();
  });

  it('shows "Not set" before the first allocation', async () => {
    answers[MY_TEAM] = ok(budget(MY_TEAM, { allocatedCents: null }));
    render(<TeamBudget teamId={MY_TEAM} teamName="Platform" />);
    expect(await screen.findByText('Not set')).toBeTruthy();
  });

  it('hides the form when the API says the team is not yours', async () => {
    render(<TeamBudget teamId={OTHER_TEAM} teamName="Platform" />);
    expect((await screen.findByRole('alert')).textContent).toContain(
      'This team is not one of yours.',
    );
    expect(screen.queryByRole('form')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Save the budget' })).toBeNull();
  });
});

describe('parseCents', () => {
  it.each([
    ['', null],
    ['1200', 120000],
    ['1200.5', 120050],
    ['1 200,50', 120050],
    ['0', 0],
    ['10000000', 1_000_000_000],
  ])('reads %j as %j', (text, cents) => {
    expect(parseCents(text)).toBe(cents);
  });

  it.each(['12,345', '-5', 'abc', '1.2.3', '10000000.01'])('refuses %j', (text) => {
    expect(parseCents(text)).toBeNaN();
  });
});
