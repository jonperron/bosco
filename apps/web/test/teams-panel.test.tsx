import { i18n } from '../src/i18n';
import TeamsPanel from '../src/teams/teams-panel';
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

const PLATFORM = '00000000-0000-4000-8000-000000000101';
const MOBILE = '00000000-0000-4000-8000-000000000102';
const sam = {
  id: '00000000-0000-4000-8000-000000000011',
  displayName: 'Sam Doe',
  email: 'sam.doe@example.com',
};
const kim = {
  id: '00000000-0000-4000-8000-000000000012',
  displayName: 'Kim Roe',
  email: 'kim.roe@example.com',
};
const samMember = { personId: sam.id, displayName: 'Sam Doe', startedAt: '2026-11-01T00:00:00Z' };

function ok(data: unknown, status = 200): Result {
  return { data, response: { status, ok: true } };
}
function failed(status: number): Result {
  return { error: {}, response: { status, ok: false } };
}

/** What the fake API answers, per path; tests replace entries to change an answer. */
let answers: Record<string, () => Promise<Result>> = {};

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
  patch: vi.fn(),
  del: vi.fn(),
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

function serve(teams: unknown[], details: Record<string, unknown>, people: unknown[]) {
  answers = {
    '/api/teams': () => Promise.resolve(ok(teams)),
    '/api/people': () => Promise.resolve(ok(people)),
  };
  for (const [id, detail] of Object.entries(details)) {
    answers[id] = () => Promise.resolve(ok(detail));
  }
}

async function renderLoaded() {
  render(<TeamsPanel />);
  await waitFor(() => expect(screen.queryByText('Loading your teams…')).toBeNull());
}

async function openPlatform() {
  const user = userEvent.setup();
  await renderLoaded();
  await user.click(screen.getByRole('button', { name: 'Platform' }));
  await screen.findByRole('heading', { name: 'Platform', level: 3 });
  return user;
}

/** The rename form waits behind the team's "Rename" button, like a person's "Edit". */
async function openRename(user: ReturnType<typeof userEvent.setup>) {
  const toggle = screen.getByRole('button', { name: 'Rename Platform' });
  expect(toggle.getAttribute('aria-expanded')).toBe('false');
  await user.click(toggle);
  expect(toggle.getAttribute('aria-expanded')).toBe('true');
  return screen.getByRole('form', { name: 'Rename Platform' });
}

describe('TeamsPanel', () => {
  beforeEach(async () => {
    for (const mock of Object.values(mocks)) mock.mockReset();
    mocks.get.mockImplementation((path: string, options?: Options) => {
      const id = options?.params?.path?.['id'];
      const answer = answers[id ?? path];
      return answer === undefined ? Promise.resolve(failed(404)) : answer();
    });
    serve(
      [
        { id: PLATFORM, name: 'Platform' },
        { id: MOBILE, name: 'Mobile' },
      ],
      { [PLATFORM]: { id: PLATFORM, name: 'Platform', members: [samMember] } },
      [kim, sam],
    );
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('shows a loading state, then the empty state', async () => {
    serve([], {}, []);
    render(<TeamsPanel />);

    expect(screen.getByText('Loading your teams…')).toBeDefined();
    expect(await screen.findByText('You have no team yet.')).toBeDefined();
    expect(mocks.get).toHaveBeenCalledWith('/api/teams');
  });

  it('is the #teams link target and says membership only scopes data', async () => {
    await renderLoaded();

    const heading = screen.getByRole('heading', { name: 'Teams', level: 2 });
    expect(heading.closest('section')?.id).toBe('teams');
    expect(screen.getByText(/Bosco never shows a number per person/)).toBeDefined();
  });

  it('is translated into French', async () => {
    await i18n.changeLanguage('fr');
    serve([], {}, []);
    render(<TeamsPanel />);

    expect(await screen.findByText('Vous n’avez encore aucune équipe.')).toBeDefined();
    expect(screen.getByRole('heading', { name: 'Équipes' })).toBeDefined();
  });

  it.each([
    [401, 'Sign in to see your teams.'],
    [503, 'Bosco is busy. Please try again in a moment.'],
    [500, 'Something went wrong. Please try again.'],
  ])('a list answered %i says: %s, and a retry loads it', async (status, message) => {
    const user = userEvent.setup();
    answers['/api/teams'] = () => Promise.resolve(failed(status));
    render(<TeamsPanel />);

    expect((await screen.findByRole('alert')).textContent).toBe(message);
    expect(screen.queryByRole('form', { name: 'New team' })).toBeNull();

    answers['/api/teams'] = () => Promise.resolve(ok([{ id: MOBILE, name: 'Mobile' }]));
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('button', { name: 'Mobile' })).toBeDefined();
  });

  it('a list that cannot reach the API says so', async () => {
    answers['/api/teams'] = () => Promise.reject(new TypeError('network'));
    render(<TeamsPanel />);

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
  });

  it('creates a team, announces it and shows the reloaded list', async () => {
    const user = userEvent.setup();
    serve([], {}, []);
    await renderLoaded();
    mocks.post.mockResolvedValue(ok({ id: MOBILE, name: 'Mobile' }, 201));
    answers['/api/teams'] = () => Promise.resolve(ok([{ id: MOBILE, name: 'Mobile' }]));

    const form = screen.getByRole('form', { name: 'New team' });
    await user.type(within(form).getByLabelText('Team name'), 'Mobile');
    await user.click(within(form).getByRole('button', { name: 'Create' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/teams', { body: { name: 'Mobile' } });
    expect(await screen.findByRole('button', { name: 'Mobile' })).toBeDefined();
    expect(screen.getAllByRole('status')[0]?.textContent).toBe('Mobile created.');
    expect((within(form).getByLabelText('Team name') as HTMLInputElement).value).toBe('');
  });

  it('a refused create keeps the name and says why', async () => {
    const user = userEvent.setup();
    await renderLoaded();
    mocks.post.mockResolvedValue(failed(400));

    const form = screen.getByRole('form', { name: 'New team' });
    await user.type(within(form).getByLabelText('Team name'), '!!');
    await user.click(within(form).getByRole('button', { name: 'Create' }));

    expect((await within(form).findByRole('alert')).textContent).toBe(
      'Check the team name: it needs a letter or a number.',
    );
    expect((within(form).getByLabelText('Team name') as HTMLInputElement).value).toBe('!!');
  });

  it('opens a team: its members, and only the people not in it to add', async () => {
    const user = await openPlatform();

    const detail = screen.getByRole('region', { name: 'Platform' });
    expect(document.activeElement).toBe(within(detail).getByRole('heading', { level: 3 }));

    expect(mocks.get).toHaveBeenCalledWith('/api/teams/{id}', {
      params: { path: { id: PLATFORM } },
    });
    const selected = screen.getByRole('button', { name: 'Platform' });
    expect(selected.getAttribute('aria-pressed')).toBe('true');
    const members = screen.getByRole('list', { name: 'Members' });
    expect(within(members).getByText('Sam Doe')).toBeDefined();

    const picker = within(screen.getByRole('form', { name: 'Add a member' })).getByLabelText(
      'Person',
    );
    const names = within(picker)
      .getAllByRole('option')
      .map((option) => option.textContent);
    expect(names).toEqual(['Choose a person', 'Kim Roe']);

    await user.click(screen.getByRole('button', { name: 'Platform' }));
    expect(screen.queryByRole('heading', { name: 'Platform', level: 3 })).toBeNull();
  });

  it('counts the teams in the card header and gives each row an initials avatar', async () => {
    await renderLoaded();

    const header = screen.getByRole('heading', { name: 'Teams', level: 2 }).parentElement;
    expect(header?.querySelector('span')?.textContent).toBe('2 teams');
    const row = screen.getByRole('button', { name: 'Platform' });
    const avatar = row.querySelector('[aria-hidden="true"]');
    expect(avatar?.textContent).toBe('P');
  });

  it('counts the teams in French', async () => {
    await i18n.changeLanguage('fr');
    serve([{ id: MOBILE, name: 'Mobile' }], {}, []);
    render(<TeamsPanel />);
    await screen.findByText('Mobile');

    const header = screen.getByRole('heading', { name: 'Équipes', level: 2 }).parentElement;
    expect(header?.querySelector('span')?.textContent).toBe('1 équipe');
  });

  it('keeps the rename form closed until asked, and counts the members', async () => {
    const user = await openPlatform();

    const detail = screen.getByRole('region', { name: 'Platform' });
    expect(within(detail).getByText('1 member')).toBeDefined();
    expect(screen.queryByRole('form', { name: 'Rename Platform' })).toBeNull();
    await openRename(user);
    await user.click(screen.getByRole('button', { name: 'Rename Platform' }));
    expect(screen.queryByRole('form', { name: 'Rename Platform' })).toBeNull();
  });

  it('a team with no members says so, and nobody left to add says so', async () => {
    const user = userEvent.setup();
    serve(
      [{ id: MOBILE, name: 'Mobile' }],
      { [MOBILE]: { id: MOBILE, name: 'Mobile', members: [] } },
      [],
    );
    await renderLoaded();
    await user.click(screen.getByRole('button', { name: 'Mobile' }));

    expect(await screen.findByText('No one is in this team yet.')).toBeDefined();
    expect(screen.getByText('Everyone you manage is already in this team.')).toBeDefined();
    expect(screen.queryByRole('form', { name: 'Add a member' })).toBeNull();
  });

  it('adds a member, then shows the reloaded team', async () => {
    const user = await openPlatform();
    mocks.post.mockResolvedValue(ok(undefined, 201));
    const kimMember = { personId: kim.id, displayName: 'Kim Roe', startedAt: samMember.startedAt };
    answers[PLATFORM] = () =>
      Promise.resolve(ok({ id: PLATFORM, name: 'Platform', members: [kimMember, samMember] }));

    const form = screen.getByRole('form', { name: 'Add a member' });
    await user.selectOptions(within(form).getByLabelText('Person'), kim.id);
    await user.click(within(form).getByRole('button', { name: 'Add' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/teams/{id}/members', {
      params: { path: { id: PLATFORM } },
      body: { personId: kim.id },
    });
    const members = screen.getByRole('list', { name: 'Members' });
    expect(await within(members).findByText('Kim Roe')).toBeDefined();
    expect(screen.getByText('Kim Roe added to the team.')).toBeDefined();
    // Kim was the last one to add: the form is gone with its button, focus stays in the team.
    expect(screen.queryByRole('form', { name: 'Add a member' })).toBeNull();
    expect(document.activeElement).toBe(
      screen.getByRole('heading', { name: 'Platform', level: 3 }),
    );
  });

  it.each([
    [404, 'This person is not among the people you manage any more.'],
    [409, 'This person is already in the team.'],
    [503, 'Bosco is busy. Please try again in a moment.'],
  ])('an add answered %i says: %s', async (status, message) => {
    const user = await openPlatform();
    mocks.post.mockResolvedValue(failed(status));

    const form = screen.getByRole('form', { name: 'Add a member' });
    await user.selectOptions(within(form).getByLabelText('Person'), kim.id);
    await user.click(within(form).getByRole('button', { name: 'Add' }));

    expect((await screen.findByRole('alert')).textContent).toBe(message);
  });

  it.each([404, 409])('an add answered %i reloads the team and the people', async (status) => {
    const user = await openPlatform();
    mocks.post.mockResolvedValue(failed(status));
    expect(within(screen.getByRole('list', { name: 'Members' })).queryByText('Kim Roe')).toBeNull();
    // Meanwhile Kim joined from another tab: the reload shows it.
    const kimMember = { personId: kim.id, displayName: 'Kim Roe', startedAt: samMember.startedAt };
    answers[PLATFORM] = () =>
      Promise.resolve(ok({ id: PLATFORM, name: 'Platform', members: [kimMember, samMember] }));

    const form = screen.getByRole('form', { name: 'Add a member' });
    await user.selectOptions(within(form).getByLabelText('Person'), kim.id);
    await user.click(within(form).getByRole('button', { name: 'Add' }));

    const members = screen.getByRole('list', { name: 'Members' });
    expect(await within(members).findByText('Kim Roe')).toBeDefined();
  });

  it('a rename answered 404 closes the team and reloads the list', async () => {
    const user = await openPlatform();
    mocks.patch.mockResolvedValue(failed(404));
    answers['/api/teams'] = () => Promise.resolve(ok([{ id: MOBILE, name: 'Mobile' }]));

    const form = await openRename(user);
    await user.click(within(form).getByRole('button', { name: 'Rename' }));

    expect(await screen.findByText('This team is not among yours any more.')).toBeDefined();
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Platform' })).toBeNull());
    expect(screen.queryByRole('region', { name: 'Platform' })).toBeNull();
  });

  it('removes a member and keeps keyboard focus in the team', async () => {
    const user = await openPlatform();
    mocks.del.mockResolvedValue({ response: { status: 204, ok: true } });
    answers[PLATFORM] = () => Promise.resolve(ok({ id: PLATFORM, name: 'Platform', members: [] }));

    await user.click(screen.getByRole('button', { name: 'Remove Sam Doe from the team' }));

    expect(mocks.del).toHaveBeenCalledWith('/api/teams/{id}/members/{personId}', {
      params: { path: { id: PLATFORM, personId: sam.id } },
    });
    expect(await screen.findByText('No one is in this team yet.')).toBeDefined();
    expect(screen.getByText('Sam Doe removed from the team.')).toBeDefined();
    expect(document.activeElement).toBe(
      screen.getByRole('heading', { name: 'Platform', level: 3 }),
    );
  });

  it('a remove that fails says so and leaves the member', async () => {
    const user = await openPlatform();
    mocks.del.mockResolvedValue(failed(500));

    await user.click(screen.getByRole('button', { name: 'Remove Sam Doe from the team' }));

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
    expect(
      within(screen.getByRole('list', { name: 'Members' })).getByText('Sam Doe'),
    ).toBeDefined();
    // The button was disabled while pending: focus waits on the team heading.
    expect(document.activeElement).toBe(
      screen.getByRole('heading', { name: 'Platform', level: 3 }),
    );
  });

  it('locks the member buttons while a remove is pending', async () => {
    const user = await openPlatform();
    let finish: (result: Result) => void = () => undefined;
    mocks.del.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));

    const remove = screen.getByRole('button', { name: 'Remove Sam Doe from the team' });
    await user.click(remove);
    expect((remove as HTMLButtonElement).disabled).toBe(true);

    finish({ response: { status: 204, ok: true } });
    await waitFor(() => expect(screen.getByText('Sam Doe removed from the team.')).toBeDefined());
  });

  it('renames a team, then reloads the team and the list', async () => {
    const user = await openPlatform();
    mocks.patch.mockResolvedValue(ok({ id: PLATFORM, name: 'Core' }));
    answers[PLATFORM] = () =>
      Promise.resolve(ok({ id: PLATFORM, name: 'Core', members: [samMember] }));
    answers['/api/teams'] = () => Promise.resolve(ok([{ id: PLATFORM, name: 'Core' }]));

    const form = await openRename(user);
    const input = within(form).getByLabelText('Team name');
    await user.clear(input);
    await user.type(input, 'Core');
    await user.click(within(form).getByRole('button', { name: 'Rename' }));

    expect(mocks.patch).toHaveBeenCalledWith('/api/teams/{id}', {
      params: { path: { id: PLATFORM } },
      body: { name: 'Core' },
    });
    expect(await screen.findByRole('heading', { name: 'Core', level: 3 })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Core' })).toBeDefined();
    // The form closes on success: focus waits on the team heading.
    expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'Core', level: 3 }));
    expect(screen.queryByRole('form', { name: 'Rename Core' })).toBeNull();
    const toggle = screen.getByRole('button', { name: 'Rename Core' });
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
  });

  it('a rename form refuses typing while its save is pending', async () => {
    const user = await openPlatform();
    let finish: (result: Result) => void = () => undefined;
    mocks.patch.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));

    const form = await openRename(user);
    await user.click(within(form).getByRole('button', { name: 'Rename' }));
    const input = within(form).getByLabelText('Team name') as HTMLInputElement;
    expect(input.readOnly).toBe(true);
    // The toggle cannot close the form under a pending save: its outcome would be lost.
    const toggle = screen.getByRole('button', { name: 'Rename Platform' });
    expect(toggle.hasAttribute('disabled')).toBe(true);

    finish(failed(503));
    expect((await within(form).findByRole('alert')).textContent).toBe(
      'Bosco is busy. Please try again in a moment.',
    );
    expect(input.readOnly).toBe(false);
    expect(toggle.hasAttribute('disabled')).toBe(false);
  });

  it('a team that is no longer mine closes and the list reloads', async () => {
    const user = userEvent.setup();
    await renderLoaded();
    answers['/api/teams'] = () => Promise.resolve(ok([{ id: PLATFORM, name: 'Platform' }]));

    await user.click(screen.getByRole('button', { name: 'Mobile' }));

    expect(await screen.findByText('This team is not among yours any more.')).toBeDefined();
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Mobile' })).toBeNull());
  });

  it('a team that fails to load offers a retry', async () => {
    const user = userEvent.setup();
    const detail = answers[PLATFORM];
    answers[PLATFORM] = () => Promise.resolve(failed(503));
    await renderLoaded();
    await user.click(screen.getByRole('button', { name: 'Platform' }));

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Bosco is busy. Please try again in a moment.',
    );
    if (detail !== undefined) answers[PLATFORM] = detail;
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('heading', { name: 'Platform', level: 3 })).toBeDefined();
  });
});
