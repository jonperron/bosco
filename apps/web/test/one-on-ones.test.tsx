import OneOnOnesTab from '../src/career/one-on-ones-tab';
import { i18n } from '../src/i18n';
import PersonPage from '../src/people/person-page';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}
interface Options {
  params?: { path?: Record<string, string> };
  body?: unknown;
}

const SAM = '00000000-0000-4000-8000-000000000011';
const CURRENT = '00000000-0000-4000-8000-000000000201';
const PAST = '00000000-0000-4000-8000-000000000202';
const ARCHIVED = '00000000-0000-4000-8000-000000000203';
const ITEM_A = '00000000-0000-4000-8000-000000000301';
const ITEM_B = '00000000-0000-4000-8000-000000000302';
const ACTION = '00000000-0000-4000-8000-000000000401';
const LIST = '/api/modules/career/people/{personId}/one-on-ones';
const ONE = '/api/modules/career/one-on-ones/{id}';

const tomorrow = new Date(Date.now() + 86_400_000).toISOString();
const summary = (id: string, scheduledAt: string, extra: object = {}) => ({
  id,
  personId: SAM,
  scheduledAt,
  archivedAt: null,
  readOnly: false,
  actionItemCount: 0,
  ...extra,
});
const detail = (id: string, scheduledAt: string, extra: object = {}) => ({
  ...summary(id, scheduledAt),
  privateNotes: '',
  sharedSummary: '',
  agenda: [],
  actionItems: [],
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

/** What GET answers, per path or per 1:1 id; tests replace entries to change an answer. */
let answers: Record<string, Result> = {};

function serve(list: unknown[], details: Record<string, unknown> = {}) {
  answers = { [LIST]: ok(list) };
  for (const [id, value] of Object.entries(details)) answers[id] = ok(value);
}

const withAgenda = detail(CURRENT, tomorrow, {
  privateNotes: 'notes before',
  agenda: [
    { id: ITEM_A, text: 'On-call rotation', source: 'manual' },
    { id: ITEM_B, text: 'Conference talk', source: 'manual' },
  ],
  actionItems: [{ id: ACTION, text: 'Book the room', doneAt: null }],
});

async function renderTab() {
  const user = userEvent.setup();
  render(<OneOnOnesTab personId={SAM} name="Sam Doe" />);
  await waitFor(() => expect(screen.queryByText('Loading the 1:1s…')).toBeNull());
  return user;
}

async function renderCurrent() {
  serve([summary(CURRENT, tomorrow)], { [CURRENT]: withAgenda });
  const user = await renderTab();
  await screen.findByText('Encrypted · only you');
  return user;
}

describe('OneOnOnesTab', () => {
  beforeEach(async () => {
    for (const mock of Object.values(mocks)) mock.mockReset();
    mocks.get.mockImplementation((path: string, options?: Options) => {
      const answer = answers[options?.params?.path?.['id'] ?? path];
      return Promise.resolve(answer ?? failed(404, 'one_on_one_not_found'));
    });
    for (const write of [mocks.post, mocks.patch, mocks.put, mocks.del]) {
      write.mockResolvedValue(ok(undefined, 204));
    }
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('shows a loading state, then Start 1:1 and no past 1:1', async () => {
    serve([]);
    render(<OneOnOnesTab personId={SAM} name="Sam Doe" />);

    expect(screen.getByText('Loading the 1:1s…')).toBeDefined();
    expect(await screen.findByRole('button', { name: 'Start 1:1' })).toBeDefined();
    expect(screen.getByText('No past 1:1 yet.')).toBeDefined();
    expect(mocks.get).toHaveBeenCalledWith(LIST, { params: { path: { personId: SAM } } });
  });

  it('starts a 1:1 for now, then shows it as the current one', async () => {
    serve([]);
    const user = await renderTab();
    mocks.post.mockImplementation(() => {
      serve([summary(CURRENT, new Date().toISOString())], {
        [CURRENT]: detail(CURRENT, new Date().toISOString()),
      });
      return Promise.resolve(ok(detail(CURRENT, new Date().toISOString()), 201));
    });

    await user.click(screen.getByRole('button', { name: 'Start 1:1' }));

    expect(await screen.findByText('Encrypted · only you')).toBeDefined();
    const [, options] = mocks.post.mock.calls[0] as [string, Options];
    const { scheduledAt } = options.body as { scheduledAt: string };
    expect(Math.abs(Date.parse(scheduledAt) - Date.now())).toBeLessThan(60_000);
    expect(screen.queryByRole('button', { name: 'Start 1:1' })).toBeNull();
  });

  it('shows the current 1:1 with its agenda, notes and action items', async () => {
    await renderCurrent();

    const agenda = screen.getByRole('list', { name: 'Agenda' });
    const items = within(agenda).getAllByRole('listitem');
    expect(items.map((item) => item.querySelector('span')?.textContent)).toEqual([
      'On-call rotation',
      'Conference talk',
    ]);
    expect((screen.getByLabelText('Private notes') as HTMLTextAreaElement).value).toBe(
      'notes before',
    );
    expect(screen.getByLabelText('Book the room')).toBeDefined();
    expect(screen.getByRole('button', { name: 'Move up: On-call rotation' })).toHaveProperty(
      'disabled',
      true,
    );
  });

  it('adds an agenda item and an action item', async () => {
    const user = await renderCurrent();

    const agendaForm = screen.getByRole('form', { name: 'Add to the agenda' });
    await user.type(within(agendaForm).getByLabelText('Agenda item'), '  Pay review  ');
    await user.click(within(agendaForm).getByRole('button', { name: 'Add to the agenda' }));
    const actionForm = screen.getByRole('form', { name: 'Add action item' });
    await user.type(within(actionForm).getByLabelText('Action item'), 'Send slides');
    await user.click(within(actionForm).getByRole('button', { name: 'Add action item' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/modules/career/one-on-ones/{id}/agenda', {
      params: { path: { id: CURRENT } },
      body: { text: 'Pay review' },
    });
    expect(mocks.post).toHaveBeenCalledWith('/api/modules/career/one-on-ones/{id}/action-items', {
      params: { path: { id: CURRENT } },
      body: { text: 'Send slides' },
    });
    await waitFor(() =>
      expect((within(agendaForm).getByLabelText('Agenda item') as HTMLInputElement).value).toBe(''),
    );
  });

  it('does not send a whitespace-only agenda item', async () => {
    const user = await renderCurrent();

    const agendaForm = screen.getByRole('form', { name: 'Add to the agenda' });
    await user.type(within(agendaForm).getByLabelText('Agenda item'), '   ');
    await user.click(within(agendaForm).getByRole('button', { name: 'Add to the agenda' }));

    expect(mocks.post).not.toHaveBeenCalled();
  });

  it('moves an agenda item down, keeping focus on it, and removes one', async () => {
    const user = await renderCurrent();

    await user.click(screen.getByRole('button', { name: 'Move down: On-call rotation' }));
    expect(mocks.put).toHaveBeenCalledWith('/api/modules/career/one-on-ones/{id}/agenda/order', {
      params: { path: { id: CURRENT } },
      body: { itemIds: [ITEM_B, ITEM_A] },
    });
    // The fake API keeps the old order: the moved item's Down button is enabled, focus is back.
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole('button', { name: 'Move down: On-call rotation' }),
      ),
    );
    await user.click(
      screen.getByRole('button', { name: 'Remove from the agenda: Conference talk' }),
    );
    expect(mocks.del).toHaveBeenCalledWith('/api/modules/career/one-on-ones/{id}/agenda/{itemId}', {
      params: { path: { id: CURRENT, itemId: ITEM_B } },
    });
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Agenda' })),
    );
  });

  it('a 1:1 that loads on retry shows its stored notes, so a save cannot blank them', async () => {
    serve([summary(CURRENT, tomorrow)]);
    answers[CURRENT] = failed(503);
    const user = await renderTab();
    const retry = await screen.findByRole('button', { name: 'Try again' });
    answers[CURRENT] = ok(withAgenda);
    await user.click(retry);

    expect(await screen.findByText('Encrypted · only you')).toBeDefined();
    expect((screen.getByLabelText('Private notes') as HTMLTextAreaElement).value).toBe(
      'notes before',
    );
  });

  it('ticks an action item done', async () => {
    const user = await renderCurrent();

    await user.click(screen.getByLabelText('Book the room'));

    expect(mocks.patch).toHaveBeenCalledWith(
      '/api/modules/career/one-on-ones/{id}/action-items/{itemId}',
      { params: { path: { id: CURRENT, itemId: ACTION } }, body: { done: true } },
    );
    // The checkbox stays enabled while the write is pending: keyboard focus is not dropped.
    await waitFor(() =>
      expect(screen.getByLabelText('Book the room').getAttribute('aria-disabled')).toBe('false'),
    );
    expect(document.activeElement).toBe(screen.getByLabelText('Book the room'));
  });

  it('saves the private notes and the shared summary, kept across a reload', async () => {
    const user = await renderCurrent();

    await user.type(screen.getByLabelText('Shared summary'), 'We agreed on the talk');
    // An item write reloads the 1:1: the unsaved summary stays.
    await user.click(screen.getByLabelText('Book the room'));
    await user.click(screen.getByRole('button', { name: 'Save' }));

    expect(mocks.patch).toHaveBeenLastCalledWith(ONE, {
      params: { path: { id: CURRENT } },
      body: { privateNotes: 'notes before', sharedSummary: 'We agreed on the talk' },
    });
    expect(await screen.findByText('Saved.')).toBeDefined();
  });

  it.each([
    [409, 'too_many_items', 'This list is full.'],
    [409, 'no_manager_key', 'Create your encryption key first (Encryption key section).'],
    [
      409,
      'one_on_one_unreadable',
      'This 1:1 holds data that does not open: it was moved or altered.',
    ],
    [429, undefined, 'Too many changes in a short time. Wait a moment, then try again.'],
    [500, undefined, 'Something went wrong. Please try again.'],
  ])('translates a failed agenda add (%i %s)', async (status, code, message) => {
    const user = await renderCurrent();
    mocks.post.mockResolvedValue(failed(status, code));

    const agendaForm = screen.getByRole('form', { name: 'Add to the agenda' });
    await user.type(within(agendaForm).getByLabelText('Agenda item'), 'Pay review');
    await user.click(within(agendaForm).getByRole('button', { name: 'Add to the agenda' }));

    expect((await within(agendaForm).findByRole('alert')).textContent).toBe(message);
    // What was typed stays, so nothing is lost.
    expect((within(agendaForm).getByLabelText('Agenda item') as HTMLInputElement).value).toBe(
      'Pay review',
    );
  });

  it('translates a refused save and a failed load, with a retry', async () => {
    const user = await renderCurrent();
    mocks.patch.mockResolvedValue(failed(409, 'one_on_one_read_only'));
    await user.click(screen.getByRole('button', { name: 'Save' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'This 1:1 is archived, or not yours to change: it can only be read.',
    );
    cleanup();

    answers = { [LIST]: failed(404, 'person_not_managed') };
    await renderTab();
    expect((await screen.findByRole('alert')).textContent).toBe(
      'This person is not among the people you manage any more.',
    );
    serve([]);
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('button', { name: 'Start 1:1' })).toBeDefined();
  });

  it('opens past and archived 1:1s read-only', async () => {
    serve(
      [
        summary(PAST, '2026-10-01T09:00:00Z', { actionItemCount: 2 }),
        summary(ARCHIVED, '2026-09-01T09:00:00Z', {
          archivedAt: '2026-09-15T09:00:00Z',
          readOnly: true,
          actionItemCount: 1,
        }),
      ],
      {
        [PAST]: detail(PAST, '2026-10-01T09:00:00Z', {
          privateNotes: 'old notes',
          agenda: [{ id: ITEM_A, text: 'Old topic', source: 'manual' }],
          actionItems: [{ id: ACTION, text: 'Done thing', doneAt: '2026-10-02T09:00:00Z' }],
        }),
        [ARCHIVED]: detail(ARCHIVED, '2026-09-01T09:00:00Z', {
          archivedAt: '2026-09-15T09:00:00Z',
          readOnly: true,
          sharedSummary: 'previous summary',
        }),
      },
    );
    const user = await renderTab();

    // A past 1:1 of mine is not the current one: Start 1:1 stays offered.
    expect(screen.getByRole('button', { name: 'Start 1:1' })).toBeDefined();
    const past = screen.getByRole('list', { name: 'Past 1:1s' });
    const [mine, archived] = within(past).getAllByRole('button');
    expect(mine?.textContent).toMatch(/· 2 action items$/);
    expect(archived?.textContent).toMatch(/· 1 action item · archived$/);

    await user.click(mine as HTMLElement);
    expect(await screen.findByText('old notes')).toBeDefined();
    expect(screen.getByText('Read only.')).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    expect(screen.queryByRole('form', { name: 'Add to the agenda' })).toBeNull();
    expect(screen.queryByRole('button', { name: /Move up/ })).toBeNull();
    expect(screen.getByLabelText('Done thing')).toHaveProperty('disabled', true);

    await user.click(archived as HTMLElement);
    expect(await screen.findByText('previous summary')).toBeDefined();
    expect(screen.getByText(/^Archived on .*: read only\.$/)).toBeDefined();
  });

  it('is translated into French', async () => {
    await i18n.changeLanguage('fr');
    serve([]);
    await renderTab();

    expect(screen.getByRole('button', { name: 'Démarrer un 1:1' })).toBeDefined();
    expect(screen.getByRole('heading', { name: '1:1 avec Sam Doe' })).toBeDefined();
  });
});

describe('PersonPage with the career module', () => {
  const sam = { id: SAM, displayName: 'Sam Doe', email: 'sam.doe@example.com' };

  beforeEach(async () => {
    for (const mock of Object.values(mocks)) mock.mockReset();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('offers the 1:1s tab when the career module is enabled', async () => {
    mocks.get.mockResolvedValue(ok([sam]));
    render(<PersonPage personId={SAM} careerEnabled />);

    expect(await screen.findByRole('button', { name: '1:1s with Sam Doe' })).toBeDefined();
  });

  it('has no 1:1s tab when the module is not enabled', async () => {
    mocks.get.mockResolvedValue(ok([sam]));
    render(<PersonPage personId={SAM} />);

    await screen.findByText(/Sam Doe/);
    expect(screen.queryByRole('button', { name: '1:1s with Sam Doe' })).toBeNull();
    expect(mocks.get).toHaveBeenCalledTimes(1);
  });

  it('opens the tab, then closes it', async () => {
    mocks.get.mockImplementation((path: string) =>
      Promise.resolve(path === '/api/people' ? ok([sam]) : ok([])),
    );
    const user = userEvent.setup();
    render(<PersonPage personId={SAM} careerEnabled />);
    const tab = await screen.findByRole('button', { name: '1:1s with Sam Doe' });

    await user.click(tab);
    expect(await screen.findByRole('region', { name: '1:1s with Sam Doe' })).toBeDefined();
    expect(tab.getAttribute('aria-expanded')).toBe('true');
    await user.click(tab);
    expect(screen.queryByRole('region', { name: '1:1s with Sam Doe' })).toBeNull();
  });
});
