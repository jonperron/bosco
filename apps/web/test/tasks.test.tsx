import { addDays, localDay, weekDays, weekStart } from '../src/tasks/dates';
import TasksPanel from '../src/tasks/tasks-panel';
import { moveTo } from '../src/tasks/tasks-api';
import type { Task } from '../src/tasks/tasks-api';
import TodayTasksCard from '../src/tasks/today-tasks-card';
import { i18n } from '../src/i18n';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Answer = { data?: unknown; error?: unknown; response: { status: number; ok?: boolean } };
type Call = (path: string, options?: unknown) => Promise<Answer>;

const mocks = vi.hoisted(() => ({
  get: vi.fn<Call>(),
  post: vi.fn<Call>(),
  patch: vi.fn<Call>(),
  del: vi.fn<Call>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
    POST: mocks.post,
    PATCH: mocks.patch,
    DELETE: mocks.del,
  }),
}));

// Wednesday 2 December 2026, local time.
const NOW = new Date(2026, 11, 2, 10, 0);
const sam = { id: 'p-sam', displayName: 'Sam Doe', email: 'sam@example.com' };

const task = (fields: Partial<Task>): Task => ({
  id: 't-1',
  title: 'Write the review',
  notes: '',
  personId: null,
  personName: null,
  dueDate: null,
  startTime: null,
  durationMinutes: null,
  doneAt: null,
  createdAt: '2026-11-30T09:00:00Z',
  ...fields,
});

const ok = (data?: unknown): Answer => ({ data, response: { status: 200, ok: true } });

/** Answers each GET by its query: the week, the undated list, the overdue range. */
function answer(lists: { week?: Task[]; undated?: Task[]; overdue?: Task[]; today?: Task[] }) {
  mocks.get.mockImplementation((path, options) => {
    if (path === '/api/people') return Promise.resolve(ok([sam]));
    const query = (options as { params: { query: Record<string, string> } }).params.query;
    if (query['undated'] === 'true') return Promise.resolve(ok(lists.undated ?? []));
    if (query['from'] === '0001-01-01') return Promise.resolve(ok(lists.overdue ?? []));
    if (query['from'] === query['to']) return Promise.resolve(ok(lists.today ?? []));
    return Promise.resolve(ok(lists.week ?? []));
  });
}

const patchBodies = () =>
  mocks.patch.mock.calls.map(([, options]) => (options as { body: unknown }).body);

beforeEach(async () => {
  vi.useFakeTimers({ now: NOW, toFake: ['Date'] });
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.post.mockResolvedValue(ok());
  mocks.patch.mockResolvedValue(ok());
  mocks.del.mockResolvedValue({ response: { status: 204, ok: true } });
  await i18n.changeLanguage('en');
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('task dates', () => {
  it('starts weeks on Monday and walks days without a time zone shift', () => {
    expect(localDay(NOW)).toBe('2026-12-02');
    expect(weekStart('2026-12-02')).toBe('2026-11-30');
    expect(weekStart('2026-12-06')).toBe('2026-11-30');
    expect(weekDays('2026-11-30').at(-1)).toBe('2026-12-06');
    expect(addDays('2027-03-28', 1)).toBe('2027-03-29');
  });
});

describe('moveTo', () => {
  const timed = task({ dueDate: '2026-12-01', startTime: '09:00', durationMinutes: 30 });

  it('keeps the duration on a time slot', () => {
    expect(moveTo(timed, { dueDate: '2026-12-03', startTime: '14:00' })).toEqual({
      dueDate: '2026-12-03',
      startTime: '14:00',
      durationMinutes: 30,
    });
  });

  it('drops the time and duration on the all-day row, and the date on the undated list', () => {
    expect(moveTo(timed, { dueDate: '2026-12-03', startTime: null })).toEqual({
      dueDate: '2026-12-03',
      startTime: null,
      durationMinutes: null,
    });
    expect(moveTo(timed, { dueDate: null, startTime: null })).toEqual({
      dueDate: null,
      startTime: null,
      durationMinutes: null,
    });
  });
});

describe('TodayTasksCard', () => {
  it('counts the done tasks and toggles one', async () => {
    answer({
      today: [
        task({ id: 't-1', dueDate: '2026-12-02' }),
        task({
          id: 't-2',
          title: 'Book the room',
          dueDate: '2026-12-02',
          doneAt: NOW.toISOString(),
        }),
      ],
    });
    render(<TodayTasksCard />);

    const card = await screen.findByRole('region', { name: "Today's tasks" });
    expect(await within(card).findByText('1 of 2 done')).toBeDefined();
    const query = (mocks.get.mock.calls[0]?.[1] as { params: { query: unknown } }).params.query;
    expect(query).toEqual({ from: '2026-12-02', to: '2026-12-02' });

    await userEvent.click(within(card).getByRole('checkbox', { name: 'Write the review' }));
    expect(patchBodies()).toEqual([{ done: true }]);
  });

  it('shows the empty state, and the failure with a retry', async () => {
    mocks.get.mockResolvedValueOnce({ response: { status: 503 } });
    render(<TodayTasksCard />);
    expect(await screen.findByText(/Bosco is busy/)).toBeDefined();

    answer({ today: [] });
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('No task for today.')).toBeDefined();
  });
});

describe('TasksPanel', () => {
  const timed = task({ id: 't-1', dueDate: '2026-12-01', startTime: '09:00', durationMinutes: 30 });
  const allDay = task({ id: 't-2', title: 'Send the budget', dueDate: '2026-12-03' });
  const undated = task({
    id: 't-3',
    title: 'Read the RFC',
    personId: sam.id,
    personName: 'Sam Doe',
  });
  const late = task({
    id: 't-4',
    title: 'Old follow-up',
    dueDate: '2026-11-20',
    personId: 'p-gone',
  });

  async function renderPanel() {
    answer({ week: [timed, allDay], undated: [undated], overdue: [late] });
    render(<TasksPanel />);
    return screen.findByRole('table');
  }

  it('lays the week out by day and hour, with the undated and overdue lists', async () => {
    const table = await renderPanel();
    const rows = within(table).getAllByRole('row');
    const hourRow = rows.find((row) => within(row).queryByRole('rowheader', { name: '09:00' }));
    expect(
      within(hourRow as HTMLElement).getByRole('button', { name: 'Edit: Write the review' }),
    ).toBeDefined();
    const allDayRow = rows.find((row) => within(row).queryByRole('rowheader', { name: 'All day' }));
    const cells = within(allDayRow as HTMLElement).getAllByRole('cell');
    expect(within(cells[3] as HTMLElement).getByText('Send the budget')).toBeDefined();

    const undatedList = screen.getByRole('region', { name: 'Undated' });
    expect(within(undatedList).getByText('Sam Doe')).toBeDefined();
    const overdue = screen.getByRole('region', { name: 'Overdue' });
    expect(within(overdue).getByText('Old follow-up')).toBeDefined();
    expect(within(overdue).getByText('Former report')).toBeDefined();
  });

  it('quick adds a task, dated when a date is given', async () => {
    await renderPanel();
    const form = screen.getByRole('form', { name: 'Add a task' });
    await userEvent.type(within(form).getByLabelText('Task'), 'Plan the offsite');
    fireEvent.change(within(form).getByLabelText('Date (optional)'), {
      target: { value: '2026-12-04' },
    });
    await userEvent.click(within(form).getByRole('button', { name: 'Add' }));
    const body = (mocks.post.mock.calls[0]?.[1] as { body: unknown }).body;
    expect(body).toEqual({ title: 'Plan the offsite', dueDate: '2026-12-04' });
  });

  it('moves a task by drag and drop onto a time slot and onto the undated list', async () => {
    const table = await renderPanel();
    const chip = within(table).getByRole('button', { name: 'Edit: Write the review' });
    const data = new Map<string, string>();
    const dataTransfer = {
      setData: (type: string, value: string) => data.set(type, value),
      getData: (type: string) => data.get(type) ?? '',
    };
    const row14 = within(table)
      .getAllByRole('row')
      .find((row) => within(row).queryByRole('rowheader', { name: '14:00' }));
    const thursday = within(row14 as HTMLElement).getAllByRole('cell')[3] as HTMLElement;

    fireEvent.dragStart(chip, { dataTransfer });
    fireEvent.drop(thursday, { dataTransfer });
    fireEvent.dragStart(chip, { dataTransfer });
    fireEvent.drop(screen.getByRole('region', { name: 'Undated' }), { dataTransfer });

    await vi.waitFor(() => expect(mocks.patch).toHaveBeenCalledTimes(2));
    expect(patchBodies()).toEqual([
      { dueDate: '2026-12-03', startTime: '14:00', durationMinutes: 30 },
      { dueDate: null, startTime: null, durationMinutes: null },
    ]);
  });

  it('schedules an undated task by dragging its row onto the all-day row', async () => {
    const table = await renderPanel();
    const data = new Map<string, string>();
    const dataTransfer = {
      setData: (type: string, value: string) => data.set(type, value),
      getData: (type: string) => data.get(type) ?? '',
    };
    const row = within(screen.getByRole('region', { name: 'Undated' })).getByRole('listitem');
    const allDay = within(table)
      .getAllByRole('row')
      .find((each) => within(each).queryByRole('rowheader', { name: 'All day' }));
    fireEvent.dragStart(row, { dataTransfer });
    fireEvent.drop(within(allDay as HTMLElement).getAllByRole('cell')[4] as HTMLElement, {
      dataTransfer,
    });
    await vi.waitFor(() => expect(mocks.patch).toHaveBeenCalledTimes(1));
    expect(patchBodies()).toEqual([
      { dueDate: '2026-12-04', startTime: null, durationMinutes: null },
    ]);
  });

  it('moves a task from the keyboard through the edit form', async () => {
    await renderPanel();
    await userEvent.click(screen.getByRole('button', { name: 'Edit: Send the budget' }));
    const form = screen.getByRole('form', { name: 'Edit the task' });
    fireEvent.change(within(form).getByLabelText('Date'), { target: { value: '2026-12-04' } });
    await userEvent.selectOptions(within(form).getByLabelText('Start time'), '10:15');
    await userEvent.type(within(form).getByLabelText('Duration (minutes)'), '45');
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));

    expect(patchBodies()).toEqual([
      {
        dueDate: '2026-12-04',
        startTime: '10:15',
        durationMinutes: 45,
      },
    ]);
    expect(screen.queryByRole('form', { name: 'Edit the task' })).toBeNull();
  });

  it('keeps a former report link as it is and deletes a task', async () => {
    await renderPanel();
    await userEvent.click(screen.getByRole('button', { name: 'Edit: Old follow-up' }));
    const form = screen.getByRole('form', { name: 'Edit the task' });
    expect(within(form).getByRole('option', { name: 'Former report' })).toBeDefined();
    await userEvent.click(within(form).getByRole('button', { name: 'Save' }));
    expect(patchBodies()[0]).not.toHaveProperty('personId');

    await userEvent.click(screen.getByRole('button', { name: 'Edit: Old follow-up' }));
    await userEvent.click(screen.getByRole('button', { name: 'Delete' }));
    expect(mocks.del.mock.calls[0]?.[1]).toEqual({ params: { path: { id: 't-4' } } });
  });

  it('says so in the form when the people cannot be loaded, with a retry', async () => {
    answer({ week: [allDay] });
    const tasksOnly = mocks.get.getMockImplementation();
    mocks.get.mockImplementation((path, options) =>
      path === '/api/people'
        ? Promise.resolve({ response: { status: 503 } })
        : (tasksOnly as Call)(path, options),
    );
    render(<TasksPanel />);
    await userEvent.click(await screen.findByRole('button', { name: 'Edit: Send the budget' }));
    expect(await screen.findByText(/could not load the people you manage/)).toBeDefined();

    answer({ week: [allDay] });
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    const form = screen.getByRole('form', { name: 'Edit the task' });
    expect(await within(form).findByRole('option', { name: 'Sam Doe' })).toBeDefined();
    expect(screen.queryByText(/could not load the people you manage/)).toBeNull();
  });

  it('shows a write failure and keeps the form open', async () => {
    await renderPanel();
    mocks.patch.mockResolvedValueOnce({ response: { status: 400, ok: false } });
    await userEvent.click(screen.getByRole('button', { name: 'Edit: Send the budget' }));
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText(/a time needs a date/)).toBeDefined();
    expect(screen.getByRole('form', { name: 'Edit the task' })).toBeDefined();
  });

  it('pages through the weeks', async () => {
    await renderPanel();
    await userEvent.click(screen.getByRole('button', { name: 'Next week' }));
    await vi.waitFor(() => {
      const queries = mocks.get.mock.calls.map(
        ([, options]) =>
          (options as { params?: { query: Record<string, string> } } | undefined)?.params?.query,
      );
      expect(queries).toContainEqual({ from: '2026-12-07', to: '2026-12-13' });
    });
  });
});
