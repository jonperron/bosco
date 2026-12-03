import PlanBuilder from '../src/career/plan-builder';
import PlanBuilderPanel from '../src/career/plan-builder-panel';
import { i18n } from '../src/i18n';
import Sidebar from '../src/sidebar';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}

const SAM = '00000000-0000-4000-8000-000000000011';
const PATH_ID = '00000000-0000-4000-8000-000000000601';
const LEVEL_1 = '00000000-0000-4000-8000-000000000611';
const LEVEL_2 = '00000000-0000-4000-8000-000000000612';
const competency = (n: number) => `00000000-0000-4000-8000-00000000062${n}`;
const TEAM = '00000000-0000-4000-8000-000000000701';

const PLACEMENT = '/api/modules/career/people/{personId}/placement';
const PATHS = '/api/modules/career/career-paths';
const PATH = '/api/modules/career/career-paths/{pathId}';
const GAP = '/api/modules/career/people/{personId}/plan-builder/gap';
const PLAN = '/api/modules/career/people/{personId}/plan-builder';
const ASSESSMENT = '/api/modules/career/people/{personId}/assessments/{competencyId}';

const edited = { editedAt: '2026-11-01T10:00:00.000Z', editedBy: null };

function ok(data: unknown, status = 200): Result {
  return { data, response: { status, ok: true } };
}
function failed(status: number, code?: string): Result {
  return { error: code === undefined ? {} : { code }, response: { status, ok: false } };
}

const row = (n: number, name: string, extra: object = {}) => ({
  competencyId: competency(n),
  name,
  selfLevel: 2,
  managerLevel: 2,
  assessedOn: '2026-11-20',
  expectedLevel: 3,
  gap: 1,
  talkItThrough: false,
  ...extra,
});

const ROWS = [
  row(1, 'Testing', { expectedLevel: 2, gap: 0 }),
  row(2, 'Design', {
    selfLevel: 3,
    managerLevel: 1,
    expectedLevel: 3,
    gap: 2,
    talkItThrough: true,
  }),
  row(3, 'Ops', { selfLevel: null, managerLevel: null, assessedOn: null, gap: null }),
  row(4, 'Writing', { expectedLevel: null, gap: null }),
  row(5, 'Mentoring'),
];
const gap = (rows: object[]) => ({
  pathId: PATH_ID,
  currentLevelId: LEVEL_1,
  targetLevelId: LEVEL_2,
  rows,
});

const mocks = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn(), put: vi.fn() }));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
    POST: mocks.post,
    PUT: mocks.put,
    DELETE: vi.fn(),
  }),
}));

let answers: Record<string, Result> = {};

function serve(extra: Record<string, Result> = {}) {
  answers = {
    [PLACEMENT]: ok({
      pathId: PATH_ID,
      currentLevelId: LEVEL_1,
      targetLevelId: LEVEL_2,
      targetDate: '2027-06-30',
    }),
    [PATHS]: ok([{ id: PATH_ID, name: 'Engineering', levelCount: 2, ...edited }]),
    [PATH]: ok({
      id: PATH_ID,
      name: 'Engineering',
      levels: [
        { id: LEVEL_1, name: 'Engineer', ...edited },
        { id: LEVEL_2, name: 'Senior engineer', ...edited },
      ],
      competencies: [],
      cells: [],
      ...edited,
    }),
    [GAP]: ok(gap(ROWS)),
    '/api/teams': ok([{ id: TEAM, name: 'Platform' }]),
    ...extra,
  };
}

const heading = () => screen.getByRole('heading', { level: 4 });
const next = () => screen.getByRole('button', { name: 'Next' });

async function toGap() {
  const user = userEvent.setup();
  render(<PlanBuilder personId={SAM} name="Sam Doe" />);
  await user.click(await screen.findByRole('button', { name: 'Next' }));
  await screen.findByRole('table', { name: 'Gap analysis' });
  return user;
}

const gapRow = (name: string) =>
  within(screen.getByRole('table', { name: 'Gap analysis' })).getByRole('row', {
    name: new RegExp(`^${name}`),
  });

describe('PlanBuilder', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
    for (const mock of Object.values(mocks)) mock.mockReset();
    serve();
    mocks.get.mockImplementation((path: string) => Promise.resolve(answers[path] ?? failed(404)));
    mocks.put.mockResolvedValue(ok({}));
    mocks.post.mockResolvedValue(
      ok({ skills: [{}], trainingItems: [], oneOnOneId: 'o', agendaItemId: 'a' }, 201),
    );
  });

  afterEach(cleanup);

  it('starts from the placement, writes nothing, then measures the gap to the target', async () => {
    await toGap();
    // The target is written as the placement by the final save only.
    expect(mocks.put).not.toHaveBeenCalled();
    expect(mocks.post).not.toHaveBeenCalled();
    expect(mocks.get).toHaveBeenCalledWith(GAP, {
      params: {
        path: { personId: SAM },
        query: { pathId: PATH_ID, currentLevelId: LEVEL_1, targetLevelId: LEVEL_2 },
      },
    });
    expect(heading().textContent).toContain('Sam Doe · step 2 of 4: Gap analysis');
    expect(document.activeElement).toBe(heading());
    const current = screen.getByRole('list', { name: 'Plan builder steps' });
    expect(within(current).getByText('Gap analysis').getAttribute('aria-current')).toBe('step');
  });

  it('requires a target level on step 1', async () => {
    serve({ [PLACEMENT]: failed(404, 'placement_not_found') });
    const user = userEvent.setup();
    render(<PlanBuilder personId={SAM} name="Sam Doe" />);
    await screen.findByRole('form', { name: 'Career path' });
    expect((screen.getByLabelText('Goal level') as HTMLSelectElement).required).toBe(true);
    await user.click(next());
    expect(mocks.put).not.toHaveBeenCalled();
  });

  it('labels each gap and highlights the rows to talk through', async () => {
    await toGap();
    expect(gapRow('Testing').textContent).toContain('At level');
    expect(gapRow('Mentoring').textContent).toContain('+1 level');
    expect(gapRow('Design').textContent).toContain('+2 levels');
    expect(gapRow('Design').classList.contains('gap-talk')).toBe(true);
    expect(gapRow('Design').textContent).toContain('talk it through before you pick');
    expect(gapRow('Mentoring').classList.contains('gap-talk')).toBe(false);
  });

  it('says why a row with no gap cannot be picked, and offers no box for it', async () => {
    const user = await toGap();
    expect(gapRow('Ops').textContent).toContain('Not assessed yet: assess it first');
    expect(gapRow('Writing').textContent).toContain('No expected level at the target');
    await user.click(next());
    expect(screen.getAllByRole('checkbox').map((box) => box.closest('label')?.textContent)).toEqual(
      ['Design · +2 levels', 'Mentoring · +1 level'],
    );
    expect(screen.getByText(/Ops · Not assessed yet/)).toBeTruthy();
    expect(screen.getByText('Testing · At level')).toBeTruthy();
  });

  it('saves an assessment typed by the manager, then reloads the gap', async () => {
    const user = await toGap();
    await user.click(screen.getByRole('button', { name: 'Assess: Ops' }));
    const form = screen.getByRole('form', { name: 'Assess: Ops' });
    expect(document.activeElement).toBe(
      within(form).getByLabelText('Self level (as the person said)'),
    );
    await user.selectOptions(within(form).getByLabelText('Self level (as the person said)'), '1');
    await user.selectOptions(within(form).getByLabelText('Your level'), '2');
    serve({ [GAP]: ok(gap([row(3, 'Ops', { selfLevel: 1, managerLevel: 2, gap: 2 })])) });
    await user.click(within(form).getByRole('button', { name: 'Save the assessment' }));
    expect(mocks.put).toHaveBeenLastCalledWith(ASSESSMENT, {
      params: { path: { personId: SAM, competencyId: competency(3) } },
      body: {
        selfLevel: 1,
        managerLevel: 2,
        assessedOn: expect.stringMatching(/^\d{4}-\d\d-\d\d$/),
      },
    });
    await waitFor(() => expect(gapRow('Ops').textContent).toContain('+2 levels'));
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Assess: Ops' }));
  });

  it('caps the picks at four', async () => {
    const many = [1, 2, 3, 4, 5].map((n) => row(n, `Skill ${n}`));
    serve({ [GAP]: ok(gap(many)) });
    const user = await toGap();
    await user.click(next());
    const boxes = screen.getAllByRole('checkbox');
    for (const box of boxes.slice(0, 4)) await user.click(box);
    expect((boxes[4] as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText('4 of 4 picked')).toBeTruthy();
    await user.click(boxes[0] as HTMLElement);
    expect((boxes[4] as HTMLButtonElement).disabled).toBe(false);
  });

  async function toAgree() {
    const user = await toGap();
    await user.click(next());
    await user.click(screen.getByRole('checkbox', { name: /Design/ }));
    await user.click(next());
    return user;
  }

  it('saves the picks and the agenda item, once', async () => {
    let answer: (result: Result) => void = () => undefined;
    mocks.post.mockReturnValue(new Promise<Result>((resolve) => (answer = resolve)));
    const user = await toAgree();
    expect(document.activeElement).toBe(heading());
    expect(screen.getByRole('list', { name: 'Skills to grow' }).textContent).toContain(
      'Design: level 1 → 3',
    );
    expect((screen.getByLabelText('1:1 agenda item') as HTMLTextAreaElement).value).toBe(
      'Agree on the growth plan: Design',
    );
    const save = screen.getByRole('button', { name: 'Save the plan' });
    await user.click(save);
    await user.click(save);
    expect((screen.getByRole('button', { name: 'Saving…' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(mocks.post).toHaveBeenCalledTimes(1);
    expect(mocks.post).toHaveBeenCalledWith(PLAN, {
      params: { path: { personId: SAM } },
      body: {
        pathId: PATH_ID,
        currentLevelId: LEVEL_1,
        targetLevelId: LEVEL_2,
        targetDate: '2027-06-30',
        competencyIds: [competency(2)],
        trainingItems: [],
        agendaText: 'Agree on the growth plan: Design',
      },
    });
    answer(ok({ skills: [{}], trainingItems: [], oneOnOneId: 'o', agendaItemId: 'a' }, 201));
    expect(await screen.findByText(/Plan saved: 1 draft skill/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Save the plan' })).toBeNull();
    // The focused button is gone: focus moves to the heading, not to the page.
    expect(document.activeElement).toBe(heading());
  });

  const itemForm = () => screen.getByRole('form', { name: 'Add a training item' });
  const itemList = () => screen.getByRole('list', { name: 'Training items to add' });

  async function addItem(
    user: ReturnType<typeof userEvent.setup>,
    title: string,
    extra: { skill?: string; cost?: string; team?: string } = {},
  ) {
    await user.click(screen.getByRole('button', { name: '+ Add' }));
    const form = itemForm();
    await user.type(within(form).getByLabelText('Item'), title);
    if (extra.skill !== undefined)
      await user.selectOptions(within(form).getByLabelText('Skill'), extra.skill);
    if (extra.cost !== undefined) await user.type(within(form).getByLabelText('Cost'), extra.cost);
    if (extra.team !== undefined)
      await user.selectOptions(within(form).getByLabelText('Team pool charged'), extra.team);
    await user.click(within(form).getByRole('button', { name: 'Add' }));
  }

  it('adds, edits and removes training items, writing nothing until the save', async () => {
    const user = await toAgree();
    await user.click(screen.getByRole('button', { name: '+ Add' }));
    // Only the picked skills can be linked.
    const skills = within(itemForm()).getByLabelText('Skill') as HTMLSelectElement;
    expect([...skills.options].map((option) => option.text)).toEqual(['No skill', 'Design']);
    await user.click(within(itemForm()).getByRole('button', { name: 'Cancel' }));
    await addItem(user, 'Testing course', { skill: 'Design', cost: '1200', team: 'Platform' });
    expect(itemList().textContent).toContain('Testing course');
    expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Training items' }));
    await addItem(user, 'Conference');
    await user.click(screen.getByRole('button', { name: 'Edit: Testing course' }));
    const edit = screen.getByRole('form', { name: 'Edit the training item' });
    await user.clear(within(edit).getByLabelText('Item'));
    await user.type(within(edit).getByLabelText('Item'), 'Design course');
    await user.click(within(edit).getByRole('button', { name: 'Save' }));
    await user.click(screen.getByRole('button', { name: 'Remove: Conference' }));
    expect(within(itemList()).getAllByRole('listitem')).toHaveLength(1);
    expect(itemList().textContent).toContain('Design course');
    expect(mocks.post).not.toHaveBeenCalled();
    mocks.post.mockResolvedValue(
      ok({ skills: [{}], trainingItems: [{}], oneOnOneId: 'o', agendaItemId: 'a' }, 201),
    );
    await user.click(screen.getByRole('button', { name: 'Save the plan' }));
    expect(mocks.post).toHaveBeenCalledWith(PLAN, {
      params: { path: { personId: SAM } },
      body: expect.objectContaining({
        trainingItems: [
          {
            year: new Date().getFullYear(),
            title: 'Design course',
            type: 'course',
            competencyId: competency(2),
            whenText: '',
            costCents: 120000,
            budgetTeamId: TEAM,
            status: 'planned',
          },
        ],
      }),
    });
    expect(await screen.findByText(/1 draft training item/)).toBeTruthy();
  });

  it('unlinks an item from a skill no longer picked', async () => {
    const user = await toAgree();
    await addItem(user, 'Design course', { skill: 'Design' });
    expect(itemList().textContent).toContain('Design course · Course · Design · No cost');
    await user.click(screen.getByRole('button', { name: 'Back' }));
    await user.click(screen.getByRole('checkbox', { name: /Design/ }));
    await user.click(screen.getByRole('checkbox', { name: /Mentoring/ }));
    await user.click(next());
    expect(itemList().textContent).toContain('Design course · Course · No skill · No cost');
    await user.click(screen.getByRole('button', { name: 'Save the plan' }));
    expect(mocks.post).toHaveBeenCalledWith(PLAN, {
      params: { path: { personId: SAM } },
      body: expect.objectContaining({
        trainingItems: [expect.objectContaining({ title: 'Design course', competencyId: null })],
      }),
    });
  });

  it('asks for the team pool of an item with a cost', async () => {
    const user = await toAgree();
    await addItem(user, 'Paid course', { cost: '50' });
    // The browser refuses the form: the team is required once a cost is typed.
    const team = within(itemForm()).getByLabelText('Team pool charged') as HTMLSelectElement;
    expect(team.required).toBe(true);
    expect(team.validity.valueMissing).toBe(true);
    expect(screen.queryByRole('list', { name: 'Training items to add' })).toBeNull();
    await user.selectOptions(within(itemForm()).getByLabelText('Team pool charged'), 'Platform');
    await user.click(within(itemForm()).getByRole('button', { name: 'Add' }));
    expect(itemList().textContent).toContain('Paid course');
  });

  it('keeps the agenda text in step with the picks until the manager edits it', async () => {
    const user = await toAgree();
    const agenda = () => screen.getByLabelText('1:1 agenda item') as HTMLTextAreaElement;
    await user.click(screen.getByRole('button', { name: 'Back' }));
    await user.click(screen.getByRole('checkbox', { name: /Mentoring/ }));
    await user.click(next());
    expect(agenda().value).toBe('Agree on the growth plan: Design, Mentoring');
    await user.clear(agenda());
    await user.type(agenda(), '   ');
    await user.click(screen.getByRole('button', { name: 'Save the plan' }));
    expect((await screen.findByRole('alert')).textContent).toContain('Check what you typed');
    expect(mocks.post).not.toHaveBeenCalled();
  });

  it('says so when no skill can be picked', async () => {
    serve({ [GAP]: ok(gap([row(1, 'Testing', { expectedLevel: 2, gap: 0 })])) });
    const user = await toGap();
    await user.click(next());
    expect(screen.getByText(/No skill has a positive gap/)).toBeTruthy();
    expect(screen.queryByRole('checkbox')).toBeNull();
  });

  it.each([
    ['skill_not_pickable', 'A picked skill has no positive gap any more'],
    ['no_manager_key', 'Create your encryption key first'],
    ['too_many_training_items', 'This training plan holds the most items allowed'],
    ['team_not_found', 'This team is not one of yours'],
    ['budget_team_required', 'A cost needs a team pool'],
    ['competency_not_found', 'This competency is gone'],
    ['invalid_year', 'This year is out of range'],
    [undefined, 'Check what you typed'],
  ])('translates the %s refusal', async (code, message) => {
    mocks.post.mockResolvedValue(failed(code === undefined ? 400 : 409, code));
    const user = await toAgree();
    await user.click(screen.getByRole('button', { name: 'Save the plan' }));
    expect((await screen.findByRole('alert')).textContent).toContain(message);
    expect(
      (screen.getByRole('button', { name: 'Save the plan' }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it('shows a gap that cannot load on step 2, and goes back to the target', async () => {
    serve({ [GAP]: failed(404, 'level_not_found') });
    const user = userEvent.setup();
    render(<PlanBuilder personId={SAM} name="Sam Doe" />);
    await user.click(await screen.findByRole('button', { name: 'Next' }));
    expect((await screen.findByRole('alert')).textContent).toContain(
      'This level is not part of the path.',
    );
    expect((next() as HTMLButtonElement).disabled).toBe(true);
    await user.click(screen.getByRole('button', { name: 'Back' }));
    expect(await screen.findByRole('form', { name: 'Career path' })).toBeTruthy();
    expect(mocks.put).not.toHaveBeenCalled();
  });

  it('sends the target date chosen on step 1, kept across a step back', async () => {
    const user = userEvent.setup();
    render(<PlanBuilder personId={SAM} name="Sam Doe" />);
    fireEvent.change(await screen.findByLabelText('Target date'), {
      target: { value: '2028-01-15' },
    });
    await user.click(next());
    await screen.findByRole('table', { name: 'Gap analysis' });
    await user.click(screen.getByRole('button', { name: 'Back' }));
    expect(((await screen.findByLabelText('Target date')) as HTMLInputElement).value).toBe(
      '2028-01-15',
    );
    await user.click(next());
    await screen.findByRole('table', { name: 'Gap analysis' });
    await user.click(next());
    await user.click(screen.getByRole('checkbox', { name: /Design/ }));
    await user.click(next());
    await user.click(screen.getByRole('button', { name: 'Save the plan' }));
    await screen.findByText(/Plan saved/);
    expect(mocks.post).toHaveBeenCalledWith(PLAN, {
      params: { path: { personId: SAM } },
      body: expect.objectContaining({ targetDate: '2028-01-15' }) as unknown,
    });
  });

  it('shows the load failure of step 1', async () => {
    serve({ [PATHS]: failed(500) });
    render(<PlanBuilder personId={SAM} name="Sam Doe" />);
    expect((await screen.findByRole('alert')).textContent).toContain('Something went wrong');
  });

  it('from the sidebar entry, builds the plan of the person picked', async () => {
    answers['/api/people'] = ok([{ id: SAM, displayName: 'Sam Doe', email: 'sam@example.com' }]);
    const user = userEvent.setup();
    render(<PlanBuilderPanel />);
    expect(screen.getByRole('region', { name: 'Plan builder' }).id).toBe('plan-builder');
    await user.selectOptions(await screen.findByLabelText('Person'), 'Sam Doe');
    await screen.findByRole('form', { name: 'Career path' });
    expect(screen.getByRole('heading', { level: 3 }).textContent).toContain(
      'Sam Doe · step 1 of 4: Person and target',
    );
  });
});

describe('Sidebar', () => {
  const account = {
    id: '00000000-0000-4000-8000-000000000001',
    personId: null,
    mode: 'local' as const,
    displayName: 'Local manager',
    email: 'manager@example.com',
  };

  afterEach(cleanup);

  it('lists the plan builder only when the career module runs', () => {
    const { rerender } = render(<Sidebar account={account} />);
    expect(screen.queryByRole('link', { name: 'Plan builder' })).toBeNull();
    rerender(<Sidebar account={account} careerEnabled />);
    expect(screen.getByRole('link', { name: 'Plan builder' }).getAttribute('href')).toBe(
      '#plan-builder',
    );
  });
});
