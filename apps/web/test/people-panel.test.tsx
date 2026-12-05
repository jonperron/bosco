import type { ApiPaths } from '@bosco/api-client';

import { i18n } from '../src/i18n';
import PeoplePanel from '../src/people/people-panel';
import PersonPage from '../src/people/person-page';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Person =
  ApiPaths['/api/people']['get']['responses'][200]['content']['application/json'][number];
interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean };
}

const sam: Person = {
  id: '00000000-0000-4000-8000-000000000011',
  displayName: 'Sam Doe',
  email: 'sam.doe@example.com',
};
const kim: Person = {
  id: '00000000-0000-4000-8000-000000000012',
  displayName: 'Kim Roe',
  email: 'kim.roe@example.com',
};
const NEW_MANAGER = 'alex.doe@example.com';

function ok(data: unknown, status = 200): Result {
  return { data, response: { status, ok: true } };
}
function failed(status: number): Result {
  return { error: {}, response: { status, ok: false } };
}

const mocks = vi.hoisted(() => ({
  get: vi.fn((): Promise<Result> =>
    Promise.resolve({ data: [], response: { status: 200, ok: true } }),
  ),
  post: vi.fn((): Promise<Result> => Promise.resolve({ response: { status: 201, ok: true } })),
  patch: vi.fn((): Promise<Result> => Promise.resolve({ response: { status: 200, ok: true } })),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ GET: mocks.get, POST: mocks.post, PATCH: mocks.patch, use: vi.fn() }),
}));

async function renderLoaded(people: Person[]) {
  mocks.get.mockResolvedValue(ok(people));
  render(<PeoplePanel />);
  await waitFor(() => expect(screen.queryByText('Loading your people…')).toBeNull());
}

/** Sam's own page: the actions on one person live there, not in the list. */
async function renderPerson(people: Person[]) {
  mocks.get.mockResolvedValue(ok(people));
  render(<PersonPage personId={sam.id} />);
  await waitFor(() => expect(screen.queryByText('Loading your people…')).toBeNull());
}

describe('PeoplePanel', () => {
  beforeEach(async () => {
    mocks.get.mockReset();
    mocks.post.mockReset();
    mocks.patch.mockReset();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('shows a loading state, then the empty state', async () => {
    mocks.get.mockResolvedValue(ok([]));
    render(<PeoplePanel />);

    expect(screen.getByText('Loading your people…')).toBeDefined();
    expect(await screen.findByText('You do not manage anyone yet.')).toBeDefined();
    expect(mocks.get).toHaveBeenCalledWith('/api/people');
  });

  it('lists the people I manage', async () => {
    await renderLoaded([kim, sam]);

    const items = screen.getAllByRole('listitem');
    expect(items).toHaveLength(2);
    expect(within(items[0] as HTMLElement).getByText(/Kim Roe/)).toBeDefined();
    expect(within(items[1] as HTMLElement).getByText(/sam\.doe@example\.com/)).toBeDefined();
  });

  it('shows each person as a row: hidden initials, name, then email apart', async () => {
    await renderLoaded([kim, sam]);

    const row = screen.getAllByRole('listitem')[1] as HTMLElement;
    const avatar = within(row).getByText('SD');
    expect(avatar.getAttribute('aria-hidden')).toBe('true');
    expect(within(row).getByText('Sam Doe')).toBeDefined();
    expect(within(row).getByText('sam.doe@example.com')).toBeDefined();
    expect(screen.getByText('2 people')).toBeDefined();
  });

  it('keeps hand-over, export and erase behind a "More actions" disclosure', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);

    expect(screen.getByRole('button', { name: 'Edit Sam Doe' })).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Hand over Sam Doe' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Export the data of Sam Doe' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Erase all the data of Sam Doe' })).toBeNull();

    const more = screen.getByRole('button', { name: 'More actions for Sam Doe' });
    expect(more.getAttribute('aria-expanded')).toBe('false');
    await user.click(more);
    expect(more.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByRole('button', { name: 'Hand over Sam Doe' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Export the data of Sam Doe' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Erase all the data of Sam Doe' })).toBeDefined();

    await user.click(more);
    expect(screen.queryByRole('button', { name: 'Hand over Sam Doe' })).toBeNull();
  });

  it('gives focus to "More actions" when the menu holding the opener was closed', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);

    const more = screen.getByRole('button', { name: 'More actions for Sam Doe' });
    await user.click(more);
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    await user.click(more);
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    await user.click(within(form).getByRole('button', { name: 'Cancel' }));

    expect(document.activeElement).toBe(more);
  });

  it('is the #people target of the navigation link', async () => {
    mocks.get.mockResolvedValue(ok([]));
    render(<PeoplePanel />);

    const heading = await screen.findByRole('heading', { name: 'My people' });
    expect(heading.closest('section')?.id).toBe('people');
  });

  it('is translated into French', async () => {
    await i18n.changeLanguage('fr');
    mocks.get.mockResolvedValue(ok([]));
    render(<PeoplePanel />);

    expect(await screen.findByText('Vous ne gérez encore personne.')).toBeDefined();
    expect(screen.getByRole('heading', { name: 'Mes personnes' })).toBeDefined();
  });

  it.each([
    [401, 'Sign in to see the people you manage.'],
    [403, 'Your account is not linked to a person yet. Please sign in again.'],
    [503, 'Bosco is busy. Please try again in a moment.'],
    [500, 'Something went wrong. Please try again.'],
  ])('a list answered %i says: %s', async (status, message) => {
    mocks.get.mockResolvedValue(failed(status));
    render(<PeoplePanel />);

    expect((await screen.findByRole('alert')).textContent).toBe(message);
    expect(screen.queryByRole('button', { name: 'Add' })).toBeNull();
  });

  it('a list that cannot reach the API says so', async () => {
    mocks.get.mockRejectedValue(new TypeError('network'));
    render(<PeoplePanel />);

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
  });

  it('creates a person, then shows the reloaded list', async () => {
    const user = userEvent.setup();
    await renderLoaded([]);
    mocks.post.mockResolvedValue(ok(sam, 201));
    mocks.get.mockResolvedValue(ok([sam]));

    const form = screen.getByRole('form', { name: 'Add a person' });
    await user.type(within(form).getByLabelText('Name'), 'Sam Doe');
    await user.type(within(form).getByLabelText('Email'), 'sam.doe@example.com');
    await user.click(within(form).getByRole('button', { name: 'Add' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/people', {
      body: { displayName: 'Sam Doe', email: 'sam.doe@example.com' },
    });
    expect(await screen.findByText(/Sam Doe/, { selector: 'li *' })).toBeDefined();
    expect(screen.getByRole('status').textContent).toBe('Sam Doe added.');
    expect(screen.getByRole('link', { name: 'Sam Doe' }).getAttribute('href')).toBe(
      `#person-${sam.id}`,
    );
    expect((within(form).getByLabelText('Name') as HTMLInputElement).value).toBe('');
  });

  it.each([
    [409, 'Another person already has this email.'],
    [400, 'Check the name and the email.'],
    [403, 'Your account is not linked to a person yet. Please sign in again.'],
    [503, 'Bosco is busy. Please try again in a moment.'],
  ])('a create answered %i says: %s and keeps the input', async (status, message) => {
    const user = userEvent.setup();
    await renderLoaded([]);
    mocks.post.mockResolvedValue(failed(status));

    const form = screen.getByRole('form', { name: 'Add a person' });
    await user.type(within(form).getByLabelText('Name'), 'Sam Doe');
    await user.type(within(form).getByLabelText('Email'), 'sam.doe@example.com');
    await user.click(within(form).getByRole('button', { name: 'Add' }));

    expect((await within(form).findByRole('alert')).textContent).toBe(message);
    expect((within(form).getByLabelText('Name') as HTMLInputElement).value).toBe('Sam Doe');
  });

  it('edits a person, sending only the fields that changed', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    mocks.patch.mockResolvedValue(ok({ ...sam, displayName: 'Sam Dee' }));
    mocks.get.mockResolvedValue(ok([{ ...sam, displayName: 'Sam Dee' }]));

    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Edit Sam Doe' });
    const name = within(form).getByLabelText('Name');
    expect(document.activeElement).toBe(name);
    await user.clear(name);
    await user.type(name, 'Sam Dee');
    await user.click(within(form).getByRole('button', { name: 'Save' }));

    expect(mocks.patch).toHaveBeenCalledWith('/api/people/{id}', {
      params: { path: { id: sam.id } },
      body: { displayName: 'Sam Dee' },
    });
    expect(await screen.findByText(/Sam Dee/)).toBeDefined();
    expect(screen.queryByRole('form', { name: /Edit/ })).toBeNull();
  });

  it('cancelling an edit sends nothing', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);

    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Cancel' }));

    expect(screen.queryByRole('form', { name: 'Edit Sam Doe' })).toBeNull();
    expect(mocks.patch).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Edit Sam Doe' }));
  });

  it.each([
    [404, 'This person is not among the people you manage any more.'],
    [409, 'This email is taken, or this person signs in with it and it cannot change.'],
  ])('an edit answered %i says: %s', async (status, message) => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    mocks.patch.mockResolvedValue(failed(status));

    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Edit Sam Doe' });
    const email = within(form).getByLabelText('Email');
    await user.clear(email);
    await user.type(email, 'kim.roe@example.com');
    await user.click(within(form).getByRole('button', { name: 'Save' }));

    expect((await within(form).findByRole('alert')).textContent).toBe(message);
  });

  it('hands a person over, then leaves only the notice and the way back', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    mocks.post.mockResolvedValue({ response: { status: 204, ok: true } });
    mocks.get.mockResolvedValue(ok([]));

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    await user.type(within(form).getByLabelText("New manager's email"), NEW_MANAGER);
    await user.click(within(form).getByRole('button', { name: 'Hand over' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/people/{id}/handover', {
      params: { path: { id: sam.id } },
      body: { toManagerEmail: NEW_MANAGER },
    });
    expect(await screen.findByText('Sam Doe handed over.')).toBeDefined();
    expect(screen.queryByRole('heading', { name: 'Sam Doe' })).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole('link', { name: 'Back to my people' }));
  });

  it.each([
    [400, 'Enter the email of the new manager.'],
    [404, 'This person is not among the people you manage any more.'],
    [409, 'The new manager reports to this person: the hand-over would make a cycle.'],
    [422, 'No other manager who signed in to Bosco has this email.'],
    [503, 'Bosco is busy. Please try again in a moment.'],
  ])('a hand-over answered %i says: %s', async (status, message) => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    mocks.post.mockResolvedValue(failed(status));

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    await user.type(within(form).getByLabelText("New manager's email"), NEW_MANAGER);
    await user.click(within(form).getByRole('button', { name: 'Hand over' }));

    expect((await within(form).findByRole('alert')).textContent).toBe(message);
    // A 404 means the row is stale: the list reloads; any other failure leaves it alone.
    expect(mocks.get).toHaveBeenCalledTimes(status === 404 ? 2 : 1);
  });

  it('a list that failed offers a retry that loads it', async () => {
    const user = userEvent.setup();
    mocks.get.mockResolvedValueOnce(failed(500));
    render(<PeoplePanel />);
    await screen.findByRole('alert');
    mocks.get.mockResolvedValue(ok([sam]));

    await user.click(screen.getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText(/Sam Doe/)).toBeDefined();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole('heading', { name: 'My people' }));
  });

  it('an add that cannot reach the API says so and keeps the input', async () => {
    const user = userEvent.setup();
    await renderLoaded([sam]);
    mocks.post.mockRejectedValue(new TypeError('network'));

    const add = screen.getByRole('form', { name: 'Add a person' });
    await user.type(within(add).getByLabelText('Name'), 'Kim Roe');
    await user.type(within(add).getByLabelText('Email'), 'kim.roe@example.com');
    await user.click(within(add).getByRole('button', { name: 'Add' }));
    expect((await within(add).findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
    expect((within(add).getByLabelText('Name') as HTMLInputElement).value).toBe('Kim Roe');
  });

  it('an edit or hand-over that cannot reach the API says so', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    mocks.post.mockRejectedValue(new TypeError('network'));
    mocks.patch.mockRejectedValue(new TypeError('network'));

    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    const edit = screen.getByRole('form', { name: 'Edit Sam Doe' });
    await user.type(within(edit).getByLabelText('Name'), 'x');
    await user.click(within(edit).getByRole('button', { name: 'Save' }));
    expect((await within(edit).findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const handover = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    await user.type(within(handover).getByLabelText("New manager's email"), NEW_MANAGER);
    await user.click(within(handover).getByRole('button', { name: 'Hand over' }));
    expect((await within(handover).findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
  });

  it("does not autofill the user's own email as the new manager's", async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    expect(within(form).getByLabelText("New manager's email").getAttribute('autocomplete')).toBe(
      'off',
    );
  });

  it('cancelling a hand-over sends nothing and returns focus to its button', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    expect(document.activeElement).toBe(within(form).getByLabelText("New manager's email"));
    await user.click(within(form).getByRole('button', { name: 'Cancel' }));

    expect(screen.queryByRole('form', { name: 'Hand over Sam Doe' })).toBeNull();
    expect(mocks.post).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
  });

  it('a 404 on an edit reloads, then says the person is no longer mine', async () => {
    const user = userEvent.setup();
    await renderPerson([sam, kim]);
    mocks.patch.mockResolvedValue(failed(404));
    mocks.get.mockResolvedValue(ok([kim]));

    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Edit Sam Doe' });
    await user.type(within(form).getByLabelText('Name'), 'x');
    await user.click(within(form).getByRole('button', { name: 'Save' }));

    expect(
      await screen.findByText('This person is not (or no longer) one of your people.'),
    ).toBeDefined();
    expect(screen.queryByText(/Sam Doe/)).toBeNull();
    expect(screen.queryByText(/Kim Roe/)).toBeNull();
  });

  it('a person page for someone not mine says so and links back to the list', async () => {
    await renderPerson([kim]);

    expect(screen.getByText('This person is not (or no longer) one of your people.')).toBeDefined();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.getByRole('link', { name: 'Back to my people' }).getAttribute('href')).toBe(
      '#people',
    );
  });

  it('another person page starts afresh: no notice, no open form, no late answer', async () => {
    const user = userEvent.setup();
    let late: (result: Result) => void = () => undefined;
    mocks.get.mockResolvedValue(ok([sam, kim]));
    mocks.patch.mockResolvedValue(ok(sam));
    const { rerender } = render(<PersonPage personId={sam.id} />);
    await screen.findByRole('heading', { name: 'Sam Doe' });
    // Sam's edit reloads, but that answer only arrives once Kim's page is on screen.
    mocks.get.mockReturnValueOnce(new Promise<Result>((resolve) => (late = resolve)));
    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Edit Sam Doe' });
    await user.type(within(form).getByLabelText('Name'), 'x');
    await user.click(within(form).getByRole('button', { name: 'Save' }));
    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));

    rerender(<PersonPage personId={kim.id} />);
    expect(await screen.findByRole('heading', { name: 'Kim Roe' })).toBeDefined();
    expect(screen.queryByRole('form')).toBeNull();
    expect(screen.getByRole('status').textContent).toBe('');
    late(ok([sam]));

    await waitFor(() => expect(mocks.get).toHaveBeenCalledTimes(3));
    expect(screen.getByRole('heading', { name: 'Kim Roe' })).toBeDefined();
    expect(screen.queryByText(/not \(or no longer\) one of your people/)).toBeNull();
  });

  it('a person page that cannot load offers a retry', async () => {
    const user = userEvent.setup();
    mocks.get.mockResolvedValueOnce(failed(500));
    render(<PersonPage personId={sam.id} />);
    await screen.findByRole('alert');
    mocks.get.mockResolvedValue(ok([sam]));

    await user.click(screen.getByRole('button', { name: 'Try again' }));

    expect(await screen.findByRole('heading', { name: 'Sam Doe' })).toBeDefined();
    expect(document.activeElement).toBe(screen.getByRole('link', { name: 'Back to my people' }));
  });

  it('a 404 on a hand-over reloads the list so the stale row goes away', async () => {
    const user = userEvent.setup();
    await renderPerson([sam, kim]);
    mocks.post.mockResolvedValue(failed(404));
    mocks.get.mockResolvedValue(ok([kim]));

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    await user.type(within(form).getByLabelText("New manager's email"), NEW_MANAGER);
    await user.click(within(form).getByRole('button', { name: 'Hand over' }));

    await waitFor(() => expect(screen.queryByText(/Sam Doe/)).toBeNull());
  });

  it('an edit form refuses typing while its save is pending', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    let finish: (result: Result) => void = () => undefined;
    mocks.patch.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));

    await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Edit Sam Doe' });
    await user.type(within(form).getByLabelText('Name'), 'x');
    await user.click(within(form).getByRole('button', { name: 'Save' }));

    expect((within(form).getByLabelText('Name') as HTMLInputElement).readOnly).toBe(true);
    expect((within(form).getByLabelText('Email') as HTMLInputElement).readOnly).toBe(true);
    finish({ response: { status: 200, ok: true } });
    await waitFor(() => expect(screen.queryByRole('form', { name: /Edit/ })).toBeNull());
  });

  it('keeps a form open while its write is pending', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    let finish: (result: Result) => void = () => undefined;
    mocks.post.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));

    await user.click(screen.getByRole('button', { name: 'More actions for Sam Doe' }));
    await user.click(screen.getByRole('button', { name: 'Hand over Sam Doe' }));
    const form = screen.getByRole('form', { name: 'Hand over Sam Doe' });
    await user.type(within(form).getByLabelText("New manager's email"), NEW_MANAGER);
    await user.click(within(form).getByRole('button', { name: 'Hand over' }));

    expect(
      (within(form).getByRole('button', { name: 'Cancel' }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole('button', { name: 'Edit Sam Doe' }) as HTMLButtonElement).disabled,
    ).toBe(true);
    finish({ response: { status: 204, ok: true } });
    expect(await screen.findByText('Sam Doe handed over.')).toBeDefined();
  });

  it('a draft typed while a create is pending survives its success', async () => {
    const user = userEvent.setup();
    await renderLoaded([]);
    let finish: (result: Result) => void = () => undefined;
    mocks.post.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));
    mocks.get.mockResolvedValue(ok([sam]));

    const form = screen.getByRole('form', { name: 'Add a person' });
    await user.type(within(form).getByLabelText('Name'), 'Sam Doe');
    await user.type(within(form).getByLabelText('Email'), 'sam.doe@example.com');
    await user.click(within(form).getByRole('button', { name: 'Add' }));
    await user.type(within(form).getByLabelText('Name'), 'K');
    finish(ok(sam, 201));

    await screen.findByText('Sam Doe added.');
    expect((within(form).getByLabelText('Name') as HTMLInputElement).value).toBe('Sam DoeK');
  });

  it('an older reload that resolves last never replaces the newer person', async () => {
    const user = userEvent.setup();
    await renderPerson([sam]);
    let older: (result: Result) => void = () => undefined;
    mocks.patch.mockResolvedValue(ok(sam));
    mocks.get
      .mockReturnValueOnce(new Promise<Result>((resolve) => (older = resolve)))
      .mockResolvedValueOnce(ok([{ ...sam, displayName: 'Sam Poe' }]));

    for (const typed of ['x', 'y']) {
      await user.click(screen.getByRole('button', { name: 'Edit Sam Doe' }));
      const form = screen.getByRole('form', { name: 'Edit Sam Doe' });
      await user.type(within(form).getByLabelText('Name'), typed);
      await user.click(within(form).getByRole('button', { name: 'Save' }));
    }
    await screen.findByRole('heading', { name: 'Sam Poe' });
    older(ok([sam]));

    await waitFor(() => expect(mocks.get).toHaveBeenCalledTimes(3));
    expect(screen.getByRole('heading', { name: 'Sam Poe' })).toBeDefined();
  });
});
