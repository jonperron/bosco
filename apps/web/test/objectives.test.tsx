import ObjectivesTab from '../src/career/objectives-tab';
import { i18n } from '../src/i18n';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}
interface Options {
  params?: { path?: Record<string, string>; query?: Record<string, number> };
  body?: unknown;
}

const SAM = '00000000-0000-4000-8000-000000000011';
const SHIP = '00000000-0000-4000-8000-000000000801';
const MENTOR = '00000000-0000-4000-8000-000000000802';
const RESULT = '00000000-0000-4000-8000-000000000811';
const ACTIVE = '00000000-0000-4000-8000-000000000901';
const ARCHIVED = '00000000-0000-4000-8000-000000000902';
const HIDDEN = '00000000-0000-4000-8000-000000000903';
const YEAR = new Date().getFullYear();

const LIST = '/api/modules/career/people/{personId}/objectives';
const ONE = '/api/modules/career/objectives/{id}';
const KEY_RESULTS = '/api/modules/career/objectives/{id}/key-results';
const KEY_RESULT = '/api/modules/career/objectives/{id}/key-results/{resultId}';
const LINK = '/api/modules/career/objectives/{id}/one-on-ones/{oneOnOneId}';
const ONE_ON_ONES = '/api/modules/career/people/{personId}/one-on-ones';

const objective = (id: string, extra: object = {}) => ({
  id,
  personId: SAM,
  year: YEAR,
  title: 'Ship the billing service',
  dueOn: `${YEAR}-06-30`,
  setOn: `${YEAR}-01-15`,
  closedOn: null,
  status: 'on_track',
  progress: 40,
  keyResults: [{ id: RESULT, text: 'Invoices sent from the new service' }],
  oneOnOneIds: [ARCHIVED],
  updatedAt: `${YEAR}-02-01T10:00:00.000Z`,
  ...extra,
});
const summary = (id: string, scheduledAt: string, readOnly: boolean) => ({
  id,
  personId: SAM,
  scheduledAt,
  archivedAt: readOnly ? `${YEAR}-03-01T10:00:00.000Z` : null,
  readOnly,
  actionItemCount: 0,
});

function ok(data: unknown, status = 200): Result {
  return { data, response: { status, ok: true } };
}
const done: Result = { response: { status: 204, ok: true } };
function failed(status: number, code?: string): Result {
  return { error: code === undefined ? {} : { code }, response: { status, ok: false } };
}

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
  patch: vi.fn(),
  put: vi.fn(),
  del: vi.fn(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
    POST: mocks.post,
    PATCH: mocks.patch,
    PUT: mocks.put,
    DELETE: mocks.del,
  }),
}));

/** What GET answers, per path; objectives per year. */
let objectives: Record<number, Result> = {};
let oneOnOnes: Result = ok([]);

async function renderTab() {
  const user = userEvent.setup();
  render(<ObjectivesTab personId={SAM} name="Sam Doe" />);
  await waitFor(() => expect(screen.queryByText('Loading the objectives…')).toBeNull());
  return user;
}

const card = (title = 'Ship the billing service') => screen.getByRole('article', { name: title });

describe('ObjectivesTab', () => {
  beforeEach(async () => {
    await i18n.changeLanguage('en');
    for (const mock of Object.values(mocks)) mock.mockReset();
    objectives = {
      [YEAR]: ok([
        objective(SHIP),
        objective(MENTOR, {
          title: 'Mentor a new hire',
          status: 'done',
          progress: 100,
          dueOn: null,
          closedOn: `${YEAR}-05-01`,
          keyResults: [],
          oneOnOneIds: [],
        }),
      ]),
    };
    oneOnOnes = ok([
      summary(ACTIVE, `${YEAR}-04-01T09:00:00.000Z`, false),
      summary(ARCHIVED, `${YEAR}-02-01T09:00:00.000Z`, true),
    ]);
    mocks.get.mockImplementation((path: string, options?: Options) => {
      if (path === ONE_ON_ONES) return Promise.resolve(oneOnOnes);
      if (path === LIST) {
        return Promise.resolve(objectives[options?.params?.query?.['year'] ?? 0] ?? ok([]));
      }
      return Promise.resolve(failed(404));
    });
    mocks.post.mockResolvedValue(ok(objective(SHIP), 201));
    mocks.patch.mockResolvedValue(done);
    mocks.put.mockResolvedValue(done);
    mocks.del.mockResolvedValue(done);
  });

  afterEach(cleanup);

  it("shows the year's objectives with status, progress, dates and key results", async () => {
    await renderTab();
    expect(screen.getByText(`1 of 2 done`)).toBeTruthy();
    expect(screen.getByText('Progress is never rolled up into team metrics.')).toBeTruthy();
    const ship = card();
    expect(ship.textContent).toContain('On track');
    expect(ship.textContent).toContain('Due Jun 30');
    expect(ship.textContent).toContain('Set Jan 15');
    expect(within(ship).getByRole('progressbar', { name: 'Progress' })).toHaveProperty('value', 40);
    expect(within(ship).getByRole('list', { name: 'Key results' }).textContent).toContain(
      'Invoices sent from the new service',
    );
    expect(card('Mentor a new hire').textContent).toContain('Done');
    expect(card('Mentor a new hire').textContent).toContain('No due date');
  });

  it('loads another year when picked', async () => {
    objectives[YEAR - 1] = ok([objective(SHIP, { year: YEAR - 1, title: 'Older goal' })]);
    const user = await renderTab();
    await user.selectOptions(screen.getByLabelText('Year'), String(YEAR - 1));
    expect(await screen.findByRole('article', { name: 'Older goal' })).toBeTruthy();
    expect(mocks.get).toHaveBeenCalledWith(LIST, {
      params: { path: { personId: SAM }, query: { year: YEAR - 1 } },
    });
  });

  it('says when the year has no objective', async () => {
    objectives = { [YEAR]: ok([]) };
    await renderTab();
    expect(screen.getByText(`No objective for ${YEAR} yet.`)).toBeTruthy();
  });

  it('shows the error and retries when the list fails', async () => {
    objectives = { [YEAR]: failed(404, 'person_not_managed') };
    const user = await renderTab();
    expect(screen.getByRole('alert').textContent).toBe(
      'This person is not among the people you manage any more.',
    );
    objectives = { [YEAR]: ok([objective(SHIP)]) };
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('article', { name: 'Ship the billing service' })).toBeTruthy();
  });

  it('adds an objective for the year shown', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: '+ Add objective' }));
    const form = screen.getByRole('form', { name: 'Add an objective' });
    await user.type(within(form).getByLabelText('Objective'), '  Lead the on-call rotation ');
    await user.type(within(form).getByLabelText('Due date'), `${YEAR}-09-30`);
    await user.click(within(form).getByRole('button', { name: 'Add' }));
    expect(mocks.post).toHaveBeenCalledWith(LIST, {
      params: { path: { personId: SAM } },
      body: {
        year: YEAR,
        title: 'Lead the on-call rotation',
        dueOn: `${YEAR}-09-30`,
        status: 'on_track',
        progress: 0,
      },
    });
    await waitFor(() =>
      expect(screen.queryByRole('form', { name: 'Add an objective' })).toBeNull(),
    );
  });

  it('edits the status and progress of an objective', async () => {
    const user = await renderTab();
    await user.click(
      within(card()).getByRole('button', { name: 'Edit: Ship the billing service' }),
    );
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.selectOptions(within(form).getByLabelText('Status'), 'at_risk');
    const progress = within(form).getByLabelText('Progress (%)');
    await user.clear(progress);
    await user.type(progress, '55');
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    expect(mocks.patch).toHaveBeenCalledWith(ONE, {
      params: { path: { id: SHIP } },
      // Only what changed: a concurrent edit of the other fields is kept.
      body: { status: 'at_risk', progress: 55 },
    });
  });

  it('keeps the edit on the selected year when the year changes while it saves', async () => {
    objectives[YEAR - 1] = ok([objective(MENTOR, { year: YEAR - 1, title: 'Older goal' })]);
    let finish: (result: Result) => void = () => undefined;
    mocks.patch.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));
    const user = await renderTab();
    await user.click(
      within(card()).getByRole('button', { name: 'Edit: Ship the billing service' }),
    );
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.selectOptions(within(form).getByLabelText('Status'), 'at_risk');
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    await user.selectOptions(screen.getByLabelText('Year'), String(YEAR - 1));
    expect(await screen.findByRole('article', { name: 'Older goal' })).toBeTruthy();
    finish(done);
    await waitFor(() => expect(mocks.get.mock.calls.length).toBeGreaterThan(4));
    expect(screen.getByRole('article', { name: 'Older goal' })).toBeTruthy();
    expect(screen.queryByRole('article', { name: 'Ship the billing service' })).toBeNull();
  });

  it('keeps Cancel disabled while the edit saves', async () => {
    mocks.patch.mockReturnValue(new Promise(() => undefined));
    const user = await renderTab();
    await user.click(
      within(card()).getByRole('button', { name: 'Edit: Ship the billing service' }),
    );
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.selectOptions(within(form).getByLabelText('Status'), 'at_risk');
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    expect(within(form).getByRole('button', { name: 'Cancel' })).toHaveProperty('disabled', true);
  });

  it('says a blank title is not valid instead of ignoring it', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: '+ Add objective' }));
    const form = screen.getByRole('form', { name: 'Add an objective' });
    await user.type(within(form).getByLabelText('Objective'), '   ');
    await user.click(within(form).getByRole('button', { name: 'Add' }));
    expect(within(form).getByRole('alert').textContent).toBe('Check what you typed.');
    expect(mocks.post).not.toHaveBeenCalled();
  });

  it('gives the focus back to Add once the add form closes', async () => {
    const user = await renderTab();
    const add = screen.getByRole('button', { name: '+ Add objective' });
    await user.click(add);
    const form = screen.getByRole('form', { name: 'Add an objective' });
    await user.click(within(form).getByRole('button', { name: 'Cancel' }));
    expect(document.activeElement).toBe(add);
  });

  it('keeps the add form draft when the year changes', async () => {
    const user = await renderTab();
    await user.click(screen.getByRole('button', { name: '+ Add objective' }));
    const form = screen.getByRole('form', { name: 'Add an objective' });
    await user.type(within(form).getByLabelText('Objective'), 'Draft goal');
    await user.selectOptions(screen.getByLabelText('Year'), String(YEAR - 1));
    await waitFor(() => expect(screen.queryByText('Loading the objectives…')).toBeNull());
    expect(
      within(screen.getByRole('form', { name: 'Add an objective' })).getByLabelText('Objective'),
    ).toHaveProperty('value', 'Draft goal');
  });

  it('gives the focus back to Edit once the edit is saved', async () => {
    const user = await renderTab();
    const edit = within(card()).getByRole('button', { name: 'Edit: Ship the billing service' });
    await user.click(edit);
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(document.activeElement).toBe(edit));
  });

  it('clears the due date with null', async () => {
    const user = await renderTab();
    await user.click(
      within(card()).getByRole('button', { name: 'Edit: Ship the billing service' }),
    );
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.clear(within(form).getByLabelText('Due date'));
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    expect(mocks.patch).toHaveBeenCalledWith(ONE, {
      params: { path: { id: SHIP } },
      body: { dueOn: null },
    });
  });

  it('says an objective found gone, once the list reloads without it', async () => {
    mocks.patch.mockResolvedValue(failed(404, 'objective_not_found'));
    const user = await renderTab();
    await user.click(
      within(card()).getByRole('button', { name: 'Edit: Ship the billing service' }),
    );
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.selectOptions(within(form).getByLabelText('Status'), 'at_risk');
    // Handed over meanwhile: the reload no longer lists it, and its card goes.
    objectives = { [YEAR]: ok([]) };
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'This objective is gone: the list was reloaded.',
    );
    expect(screen.queryByRole('article', { name: 'Ship the billing service' })).toBeNull();
  });

  it('closes an unchanged edit without a request', async () => {
    const user = await renderTab();
    await user.click(
      within(card()).getByRole('button', { name: 'Edit: Ship the billing service' }),
    );
    const loads = mocks.get.mock.calls.length;
    const form = screen.getByRole('form', { name: 'Edit the objective' });
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    expect(screen.queryByRole('form', { name: 'Edit the objective' })).toBeNull();
    expect(mocks.patch).not.toHaveBeenCalled();
    expect(mocks.get.mock.calls.length).toBe(loads);
  });

  it('adds and removes a key result', async () => {
    const user = await renderTab();
    const ship = card();
    await user.type(within(ship).getByLabelText('New key result'), 'Old billing switched off');
    await user.click(within(ship).getByRole('button', { name: 'Add the key result' }));
    expect(mocks.post).toHaveBeenCalledWith(KEY_RESULTS, {
      params: { path: { id: SHIP } },
      body: { text: 'Old billing switched off' },
    });
    await user.click(
      within(ship).getByRole('button', {
        name: 'Remove the key result: Invoices sent from the new service',
      }),
    );
    expect(mocks.del).toHaveBeenCalledWith(KEY_RESULT, {
      params: { path: { id: SHIP, resultId: RESULT } },
    });
  });

  it('says a full key result list is full', async () => {
    mocks.post.mockResolvedValue(failed(409, 'too_many_items'));
    const user = await renderTab();
    const ship = card();
    await user.type(within(ship).getByLabelText('New key result'), 'One more');
    await user.click(within(ship).getByRole('button', { name: 'Add the key result' }));
    expect((await within(ship).findByRole('alert')).textContent).toBe('This list is full.');
  });

  it("links one of the person's active 1:1s, and never an archived one", async () => {
    const user = await renderTab();
    const ship = card();
    const linked = within(ship).getByRole('list', { name: 'Linked 1:1s' });
    expect(within(linked).getAllByRole('listitem')).toHaveLength(1);
    const picker = within(ship).getByLabelText('1:1 to link');
    const options = within(picker)
      .getAllByRole('option')
      .map((option) => option.getAttribute('value'));
    // The archived 1:1 is already linked, and could not be: only the active one is offered.
    expect(options).toEqual([ACTIVE]);
    await user.click(within(ship).getByRole('button', { name: 'Link the 1:1' }));
    expect(mocks.put).toHaveBeenCalledWith(LINK, {
      params: { path: { id: SHIP, oneOnOneId: ACTIVE } },
    });
    expect(mocks.get).toHaveBeenCalledWith(ONE_ON_ONES, { params: { path: { personId: SAM } } });
  });

  it('says why a 1:1 cannot be linked', async () => {
    mocks.put.mockResolvedValue(failed(409, 'one_on_one_not_linkable'));
    const user = await renderTab();
    const ship = card();
    await user.click(within(ship).getByRole('button', { name: 'Link the 1:1' }));
    expect((await within(ship).findByRole('alert')).textContent).toBe(
      'Only an active 1:1 of yours with this person can be linked.',
    );
  });

  it('offers no link when the person has no active 1:1', async () => {
    oneOnOnes = ok([summary(ARCHIVED, `${YEAR}-02-01T09:00:00.000Z`, true)]);
    await renderTab();
    expect(within(card()).queryByRole('button', { name: 'Link the 1:1' })).toBeNull();
    expect(card().textContent).toContain('No 1:1 to link: start one in the 1:1s tab.');
  });

  it('unlinks a 1:1, including one this manager cannot read', async () => {
    objectives = { [YEAR]: ok([objective(SHIP, { oneOnOneIds: [ARCHIVED, HIDDEN] })]) };
    const user = await renderTab();
    const linked = within(card()).getByRole('list', { name: 'Linked 1:1s' });
    expect(linked.textContent).toContain('A 1:1 you cannot open');
    const unlink = within(linked).getAllByRole('button', { name: /^Unlink/ });
    expect(unlink).toHaveLength(2);
    await user.click(unlink[1] as HTMLElement);
    expect(mocks.del).toHaveBeenCalledWith(LINK, {
      params: { path: { id: SHIP, oneOnOneId: HIDDEN } },
    });
  });
});
