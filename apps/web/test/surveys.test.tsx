import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { i18n } from '../src/i18n';
import Root from '../src/root';
import type { Survey } from '../src/surveys/surveys-api';
import SurveysPanel from '../src/surveys/surveys-panel';

type Answer = { data?: unknown; error?: unknown; response: { status: number; ok?: boolean } };
type Call = (path: string, options?: unknown) => Promise<Answer>;

const mocks = vi.hoisted(() => ({
  get: vi.fn<Call>(),
  post: vi.fn<Call>(),
  put: vi.fn<Call>(),
  del: vi.fn<Call>(),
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

const TOKEN = 'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';
const people = ['Sam Doe', 'Lee Roe', 'Kim Poe', 'Ana Loe'].map((displayName, index) => ({
  id: `p-${index}`,
  displayName,
  email: `person${index}@example.com`,
}));

const survey = (fields: Partial<Survey>): Survey => ({
  id: 's-1',
  title: 'Team climate',
  language: 'en',
  questions: [{ kind: 'scale', prompt: 'How do you feel?' }],
  state: 'draft',
  canRemind: false,
  createdAt: '2026-12-01T09:00:00Z',
  counts: { recipients: 0, sent: 0, answered: 0, missing: 0 },
  personIds: [],
  results: null,
  ...fields,
});

const ok = (data?: unknown, status = 200): Answer => ({ data, response: { status, ok: true } });
const refused = (status: number): Answer => ({ response: { status, ok: false } });

/** Answers the reads: the list, one survey, the people and the teams. */
function answer(list: Survey[], one: Survey = list[0] ?? survey({})) {
  mocks.get.mockImplementation((path) => {
    if (path === '/api/modules/surveys/surveys') return Promise.resolve(ok(list));
    if (path === '/api/modules/surveys/surveys/{id}') return Promise.resolve(ok(one));
    if (path === '/api/people') return Promise.resolve(ok(people));
    if (path === '/api/teams') return Promise.resolve(ok([{ id: 't-1', name: 'Platform' }]));
    if (path === '/api/teams/{id}') {
      return Promise.resolve(
        ok({
          id: 't-1',
          name: 'Platform',
          members: people.slice(0, 3).map((person) => ({
            personId: person.id,
            displayName: person.displayName,
            startedAt: '2026-01-01T00:00:00Z',
          })),
        }),
      );
    }
    return Promise.resolve(refused(404));
  });
}

const bodyOf = (mock: typeof mocks.post, path: string) =>
  (mock.mock.calls.find(([called]) => called === path)?.[1] as { body: unknown } | undefined)?.body;

/** Pastes a value in one go: typing it key by key re-renders the whole form per key. */
async function fill(user: ReturnType<typeof userEvent.setup>, field: HTMLElement, value: string) {
  await user.click(field);
  await user.paste(value);
}

beforeEach(async () => {
  for (const mock of Object.values(mocks)) mock.mockReset();
  await i18n.changeLanguage('en');
  window.history.replaceState(null, '', '/');
});

afterEach(cleanup);

describe('SurveysPanel', () => {
  it('shows a loading state, then an error with a retry that works, then the empty list', async () => {
    mocks.get.mockResolvedValueOnce(refused(500));
    render(<SurveysPanel />);
    expect(screen.getByRole('status').textContent).toBe('Loading your surveys…');
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );

    answer([]);
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText(/No survey yet/)).toBeDefined();
  });

  it('creates a draft with questions and a team picked as recipients', async () => {
    answer([]);
    mocks.post.mockResolvedValue(ok(survey({ id: 's-new' }), 201));
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);
    await screen.findByText(/No survey yet/);

    await user.click(screen.getByRole('button', { name: 'New survey' }));
    const form = screen.getByRole('form', { name: 'New survey' });
    await fill(user, within(form).getByLabelText('Title'), 'Team climate');
    await user.selectOptions(within(form).getByLabelText(/Language/), 'en');
    await fill(user, within(form).getByLabelText('Question'), 'How do you feel?');
    await user.click(within(form).getByRole('button', { name: 'Add a question' }));
    const second = within(form).getByRole('group', { name: 'Question 2' });
    await fill(user, within(second).getByLabelText('Question'), 'Which day?');
    await user.selectOptions(within(second).getByLabelText('Kind of answer'), 'choice');
    await fill(user, within(second).getByLabelText(/Options/), 'Monday\nFriday');
    // The team adds its members; one more picked by hand; one unticked again.
    await user.selectOptions(await within(form).findByLabelText('Team'), 't-1');
    await user.click(within(form).getByRole('button', { name: "Add the team's members" }));
    await user.click(within(form).getByRole('checkbox', { name: 'Ana Loe' }));
    await user.click(within(form).getByRole('checkbox', { name: 'Sam Doe' }));
    expect(within(form).getByText(/3 people picked/)).toBeDefined();
    await user.click(within(form).getByRole('button', { name: 'Save the draft' }));

    expect(bodyOf(mocks.post, '/api/modules/surveys/surveys')).toEqual({
      title: 'Team climate',
      language: 'en',
      closesOn: null,
      questions: [
        { kind: 'scale', prompt: 'How do you feel?' },
        { kind: 'choice', prompt: 'Which day?', options: ['Monday', 'Friday'] },
      ],
      personIds: ['p-1', 'p-2', 'p-3'],
    });
    await waitFor(() =>
      expect(mocks.get).toHaveBeenCalledWith('/api/modules/surveys/surveys/{id}', {
        params: { path: { id: 's-new' } },
      }),
    );
  });

  it('saves a draft once, however fast the save button is clicked', async () => {
    answer([]);
    let saved: (value: Answer) => void = () => undefined;
    mocks.post.mockImplementation(
      () =>
        new Promise((resolve) => {
          saved = resolve;
        }),
    );
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);
    await screen.findByText(/No survey yet/);
    await user.click(screen.getByRole('button', { name: 'New survey' }));
    const form = screen.getByRole('form', { name: 'New survey' });
    await fill(user, within(form).getByLabelText('Title'), 'Team climate');
    await fill(user, within(form).getByLabelText('Question'), 'How do you feel?');
    const save = within(form).getByRole('button', { name: 'Save the draft' });
    await user.click(save);
    await user.click(save);
    expect(mocks.post).toHaveBeenCalledTimes(1);
    saved(ok(survey({ id: 's-new' }), 201));
    await waitFor(() => expect(screen.queryByRole('form', { name: 'New survey' })).toBeNull());
  });

  it('keeps a draft’s recipients and waits to save while the people cannot be read', async () => {
    const draft = survey({ personIds: ['p-0', 'p-1', 'p-2'] });
    answer([draft]);
    const reads = mocks.get.getMockImplementation();
    mocks.get.mockImplementation((path, options) =>
      path === '/api/people'
        ? Promise.resolve(refused(500))
        : (reads?.(path, options) ?? Promise.resolve(refused(404))),
    );
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);
    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = screen.getByRole('form', { name: 'Edit the draft' });
    await screen.findByText(/The people to ask could not be loaded/);
    expect(within(form).getByRole('button', { name: 'Save the draft' })).toHaveProperty(
      'disabled',
      true,
    );
    expect(mocks.put).not.toHaveBeenCalled();
  });

  it('keeps a new selection when an earlier action lands', async () => {
    const other = survey({ id: 's-2', title: 'Other survey', state: 'closed' });
    const draft = survey({ counts: { recipients: 3, sent: 0, answered: 0, missing: 0 } });
    answer([draft, other]);
    mocks.get.mockImplementation((path, options) => {
      if (path === '/api/modules/surveys/surveys') return Promise.resolve(ok([draft, other]));
      const id = (options as { params: { path: { id: string } } }).params.path.id;
      return Promise.resolve(ok(id === 's-2' ? other : draft));
    });
    let opened: (value: Answer) => void = () => undefined;
    mocks.post.mockImplementation(
      () =>
        new Promise((resolve) => {
          opened = resolve;
        }),
    );
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);
    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    await user.click(await screen.findByRole('button', { name: 'Open and send the links' }));
    await user.click(screen.getByRole('button', { name: 'Other survey' }));
    await screen.findByRole('article', { name: 'Other survey' });
    opened(ok(survey({ state: 'open' })));
    // The open landed: the list reloads once more.
    await waitFor(() =>
      expect(
        mocks.get.mock.calls.filter(([path]) => path === '/api/modules/surveys/surveys'),
      ).toHaveLength(2),
    );
    expect(await screen.findByRole('article', { name: 'Other survey' })).toBeDefined();
    expect(screen.queryByRole('article', { name: 'Team climate' })).toBeNull();
  });

  it('caps the recipients at 100 in the picker, and says why save waits', async () => {
    const many = Array.from({ length: 101 }, (_, index) => ({
      id: `m-${index}`,
      displayName: `Member ${index}`,
      email: `member${index}@example.com`,
    }));
    answer([]);
    const reads = mocks.get.getMockImplementation();
    mocks.get.mockImplementation((path, options) => {
      if (path === '/api/people') return Promise.resolve(ok(many));
      if (path === '/api/teams/{id}') {
        const members = many.map((person) => ({
          personId: person.id,
          displayName: person.displayName,
          startedAt: '2026-01-01T00:00:00Z',
        }));
        return Promise.resolve(ok({ id: 't-1', name: 'Platform', members }));
      }
      return reads?.(path, options) ?? Promise.resolve(refused(404));
    });
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);
    await screen.findByText(/No survey yet/);
    await user.click(screen.getByRole('button', { name: 'New survey' }));
    const form = screen.getByRole('form', { name: 'New survey' });
    await user.selectOptions(await within(form).findByLabelText('Team'), 't-1');
    await user.click(within(form).getByRole('button', { name: "Add the team's members" }));
    expect(within(form).getByRole('alert').textContent).toBe(
      'A survey takes at most 100 recipients: untick some people.',
    );
    const save = within(form).getByRole('button', { name: 'Save the draft' });
    expect(save).toHaveProperty('disabled', true);
    await user.click(within(form).getByRole('checkbox', { name: 'Member 0' }));
    expect(within(form).queryByRole('alert')).toBeNull();
    expect(save).toHaveProperty('disabled', false);
  });

  it('shows the 422 of a survey opened with fewer than 3 recipients', async () => {
    const draft = survey({ counts: { recipients: 2, sent: 0, answered: 0, missing: 0 } });
    answer([draft]);
    mocks.post.mockResolvedValue(refused(422));
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);

    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    expect(await screen.findByText('2 recipients.')).toBeDefined();
    await user.click(screen.getByRole('button', { name: 'Open and send the links' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'A survey opens only with 3 to 100 recipients: change the draft’s recipients first.',
    );
  });

  it('shows counts only while open, results after closing, and the 24-hour limit', async () => {
    const remindedAt = '2026-12-04T09:00:00Z';
    const open = survey({
      state: 'open',
      remindedAt,
      counts: { recipients: 4, sent: 4, answered: 2, missing: 2 },
    });
    answer([open]);
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);

    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    const detail = await screen.findByRole('article', { name: 'Team climate' });
    const counts = detail.querySelector('dl');
    expect(counts?.textContent).toBe('Links sent4Answered2Missing2');
    expect(
      within(detail).getByText('Results appear once the survey is closed, with 5 answers minimum.'),
    ).toBeDefined();
    expect(within(detail).queryByRole('heading', { name: 'Results' })).toBeNull();
    const remind = within(detail).getByRole('button', {
      name: 'Send a reminder to all recipients',
    });
    expect(remind).toHaveProperty('disabled', true);
    expect(remind.getAttribute('aria-describedby')).toBeTruthy();
    expect(within(detail).getByText(/the next one is possible from/)).toBeDefined();
  });

  it('shows the 429 of a reminder sent within 24 hours', async () => {
    const open = survey({
      state: 'open',
      canRemind: true,
      counts: { recipients: 4, sent: 4, answered: 2, missing: 2 },
    });
    answer([open]);
    mocks.post.mockResolvedValue(refused(429));
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);

    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    await user.click(
      await screen.findByRole('button', { name: 'Send a reminder to all recipients' }),
    );
    expect(mocks.post).toHaveBeenCalledWith('/api/modules/surveys/surveys/{id}/reminders', {
      params: { path: { id: 's-1' } },
    });
    expect((await screen.findByRole('alert')).textContent).toBe(
      'A reminder already went out less than 24 hours ago. Try again later.',
    );
  });

  it('shows each result from 5 answers: distribution, mean, texts; none below', async () => {
    const closed = survey({
      state: 'closed',
      questions: [
        { kind: 'scale', prompt: 'How do you feel?' },
        { kind: 'choice', prompt: 'Which day?', options: ['Monday', 'Friday'] },
        { kind: 'text', prompt: 'Anything else?' },
        { kind: 'text', prompt: 'Rarely answered' },
      ],
      counts: { recipients: 4, sent: 4, answered: 4, missing: 0 },
      results: [
        { answered: 5, counts: [0, 1, 1, 2, 1], mean: 3.6, texts: [] },
        { answered: 5, counts: [2, 3], texts: [] },
        { answered: 5, counts: [], texts: ['More coffee', 'All good', 'More coffee'] },
        { answered: 4, counts: [], texts: [] },
      ],
    });
    answer([closed]);
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);

    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    const detail = await screen.findByRole('article', { name: 'Team climate' });
    expect(within(detail).getByText('Mean: 3.6 out of 5')).toBeDefined();
    expect(within(detail).getByText('Friday').parentElement?.textContent).toBe('Friday 3');
    expect(within(detail).getAllByText('More coffee')).toHaveLength(2);
    expect(
      within(detail).getByText('Fewer than 5 people answered this question: no result shown.'),
    ).toBeDefined();
    expect(
      within(detail).queryByRole('button', { name: 'Send a reminder to all recipients' }),
    ).toBeNull();
  });

  it('shows no result for a survey closed with fewer than 5 answers', async () => {
    answer([
      survey({ state: 'closed', counts: { recipients: 4, sent: 4, answered: 4, missing: 0 } }),
    ]);
    const user = userEvent.setup({ delay: null });
    render(<SurveysPanel />);

    await user.click(await screen.findByRole('button', { name: 'Team climate' }));
    const detail = await screen.findByRole('article', { name: 'Team climate' });
    expect(within(detail).getByText('Results show once 5 people have answered.')).toBeDefined();
    expect(within(detail).queryByText(/once the survey is closed/)).toBeNull();
  });
});

describe('the answer page', () => {
  const form = {
    title: 'Climat d’équipe',
    language: 'fr',
    closesOn: '2026-12-20',
    questions: [
      { kind: 'scale', prompt: 'Comment allez-vous ?' },
      { kind: 'choice', prompt: 'Quel jour ?', options: ['Lundi', 'Vendredi'] },
      { kind: 'text', prompt: 'Autre chose ?' },
    ],
  };

  it('strips the token from the address bar, posts it, and answers in the survey language', async () => {
    window.history.replaceState(null, '', `/s#${TOKEN}`);
    mocks.post.mockImplementation((path) =>
      Promise.resolve(path.endsWith('/form') ? ok(form) : ok(undefined, 204)),
    );
    const user = userEvent.setup({ delay: null });
    render(<Root pathname="/s" />);

    expect(window.location.hash).toBe('');
    expect(window.location.href).not.toContain(TOKEN);
    expect(mocks.get).not.toHaveBeenCalled();
    const page = await screen.findByRole('form', { name: 'Climat d’équipe' });
    expect(bodyOf(mocks.post, '/api/public/modules/surveys/form')).toEqual({ token: TOKEN });
    // The app is in English; the survey is French, and so is its page.
    expect(within(page).getByText(/Vos réponses sont anonymes/)).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Français' })).toBeNull();

    await user.click(within(page).getByRole('radio', { name: '4' }));
    await user.click(within(page).getByRole('radio', { name: 'Vendredi' }));
    await user.click(within(page).getByRole('button', { name: 'Envoyer mes réponses' }));

    expect(bodyOf(mocks.post, '/api/public/modules/surveys/answers')).toEqual({
      token: TOKEN,
      answers: [4, 1, null],
    });
    expect(await screen.findByRole('heading', { level: 1, name: 'Merci' })).toBeDefined();
  });

  it('shows the same invalid link for no token, an unknown token and a used one', async () => {
    render(<Root pathname="/s" />);
    const noToken = screen.getByRole('heading', { level: 1 }).parentElement?.textContent;
    expect(mocks.post).not.toHaveBeenCalled();
    cleanup();

    window.history.replaceState(null, '', `/s#${TOKEN}`);
    mocks.post.mockResolvedValue(refused(404));
    render(<Root pathname="/s" />);
    await screen.findByRole('heading', { level: 1, name: 'This link does not work' });
    expect(screen.getByRole('heading', { level: 1 }).parentElement?.textContent).toBe(noToken);
    cleanup();

    // Used between loading the form and sending it: the answer's 404 lands there too.
    window.history.replaceState(null, '', `/s#${TOKEN}`);
    mocks.post.mockImplementation((path) =>
      Promise.resolve(path.endsWith('/form') ? ok(form) : refused(404)),
    );
    const user = userEvent.setup({ delay: null });
    render(<Root pathname="/s" />);
    await user.click(await screen.findByRole('button', { name: 'Envoyer mes réponses' }));
    await screen.findByRole('heading', { level: 1, name: 'This link does not work' });
    expect(screen.getByRole('heading', { level: 1 }).parentElement?.textContent).toBe(noToken);
  });

  it('says the form could not load on a server error, never showing a raw key', async () => {
    window.history.replaceState(null, '', `/s#${TOKEN}`);
    mocks.post.mockResolvedValue(refused(503));
    render(<Root pathname="/s" />);
    expect((await screen.findByRole('alert')).textContent).toBe(
      'The survey could not be loaded. Please try again.',
    );
  });

  it('keeps the answers and says so when sending fails, with the limit in its own words', async () => {
    window.history.replaceState(null, '', `/s#${TOKEN}`);
    mocks.post.mockImplementation((path) =>
      Promise.resolve(path.endsWith('/form') ? ok({ ...form, language: 'en' }) : refused(429)),
    );
    const user = userEvent.setup({ delay: null });
    render(<Root pathname="/s" />);
    await user.type(await screen.findByLabelText('Autre chose ?'), 'Merci');
    await user.click(screen.getByRole('button', { name: 'Send my answers' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Too many attempts from this network. Please wait a moment and try again.',
    );
    expect(screen.getByLabelText('Autre chose ?')).toHaveProperty('value', 'Merci');
  });
});
