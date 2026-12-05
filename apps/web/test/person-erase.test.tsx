import type { ApiPaths } from '@bosco/api-client';

import { i18n } from '../src/i18n';
import PersonPage from '../src/people/person-page';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Person =
  ApiPaths['/api/people']['get']['responses'][200]['content']['application/json'][number];
interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean; headers: Headers };
}

const sam: Person = {
  id: '00000000-0000-4000-8000-000000000011',
  displayName: 'Sam Doé',
  email: 'sam.doe@example.com',
};

const mocks = vi.hoisted(() => ({
  people: vi.fn<() => Promise<Result>>(),
  erase: vi.fn<(path: string, options: unknown) => Promise<Result>>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    GET: () => mocks.people(),
    DELETE: (path: string, options: unknown) => mocks.erase(path, options),
    use: vi.fn(),
  }),
}));

function ok(data: unknown): Result {
  return { data, response: { status: 200, ok: true, headers: new Headers() } };
}
function failed(status: number, error: unknown = {}, headers: HeadersInit = {}): Result {
  return { error, response: { status, ok: false, headers: new Headers(headers) } };
}
const ERASED: Result = { response: { status: 204, ok: true, headers: new Headers() } };

// Export and erase sit behind the row's "More actions" disclosure: open it.
async function renderSam(more = 'More actions for Sam Doé') {
  mocks.people.mockResolvedValue(ok([sam]));
  render(<PersonPage personId={sam.id} />);
  await waitFor(() => expect(screen.queryByText('Loading your people…')).toBeNull());
  fireEvent.click(await screen.findByRole('button', { name: more }));
}

async function openConfirm() {
  const user = userEvent.setup();
  await renderSam();
  await user.click(screen.getByRole('button', { name: 'Erase all the data of Sam Doé' }));
  return user;
}

const lee: Person = {
  id: '00000000-0000-4000-8000-000000000012',
  displayName: 'Lee Roy',
  email: 'lee.roy@example.com',
};

describe('PersonPage erase', () => {
  beforeEach(async () => {
    mocks.people.mockReset();
    mocks.erase.mockReset();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  it('asks to confirm, naming the person and saying it cannot be undone', async () => {
    await openConfirm();

    const confirm = screen.getByRole('group', { name: 'Erase Sam Doé?' });
    expect(confirm.textContent).toContain('This cannot be undone.');
    expect(document.activeElement).toBe(within(confirm).getByRole('button', { name: 'Cancel' }));
    expect(mocks.erase).not.toHaveBeenCalled();
  });

  it.each([
    [
      'the Cancel button',
      async (user: ReturnType<typeof userEvent.setup>) => {
        await user.click(screen.getByRole('button', { name: 'Cancel' }));
      },
    ],
    [
      'Escape',
      async (user: ReturnType<typeof userEvent.setup>) => {
        await user.keyboard('{Escape}');
      },
    ],
  ])('cancels with %s, erases nothing and gives focus back', async (_case, cancel) => {
    const user = await openConfirm();

    await cancel(user);

    expect(screen.queryByRole('group', { name: 'Erase Sam Doé?' })).toBeNull();
    expect(document.activeElement).toBe(
      screen.getByRole('button', { name: 'Erase all the data of Sam Doé' }),
    );
    expect(mocks.erase).not.toHaveBeenCalled();
  });

  it('does not hide another person when an older erase ends after the page changed', async () => {
    const user = userEvent.setup();
    mocks.people.mockResolvedValue(ok([sam, lee]));
    const { rerender } = render(<PersonPage personId={sam.id} />);
    fireEvent.click(await screen.findByRole('button', { name: 'More actions for Sam Doé' }));
    await user.click(screen.getByRole('button', { name: 'Erase all the data of Sam Doé' }));
    let finish: (result: Result) => void = () => undefined;
    mocks.erase.mockReturnValue(new Promise<Result>((resolve) => (finish = resolve)));
    await user.click(screen.getByRole('button', { name: 'Erase permanently' }));

    rerender(<PersonPage personId={lee.id} />);
    await screen.findByText('Lee Roy');
    finish(ERASED);

    await waitFor(() => expect(screen.getByRole('status').textContent).toBe(''));
    expect(screen.getByText('Lee Roy')).toBeTruthy();
  });

  it('erases on confirm, leaves only the notice and the way back to the list', async () => {
    const user = await openConfirm();
    mocks.erase.mockResolvedValue(ERASED);
    mocks.people.mockResolvedValue(ok([]));

    await user.click(screen.getByRole('button', { name: 'Erase permanently' }));

    expect(mocks.erase).toHaveBeenCalledWith('/api/people/{id}', {
      params: { path: { id: sam.id } },
    });
    expect(await screen.findByText('Sam Doé erased.')).toBeDefined();
    expect(screen.queryByRole('heading', { name: 'Sam Doé' })).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
    // Not "no longer one of your people": the notice already says what happened.
    expect(screen.queryByText(/no longer one of your people/)).toBeNull();
    const back = screen.getByRole('link', { name: 'Back to my people' });
    expect(back.getAttribute('href')).toBe('#people');
    expect(document.activeElement).toBe(back);
  });

  it.each([
    [
      '409 still_manages',
      failed(409, { code: 'still_manages' }),
      'This person still manages people: hand them over to another manager first.',
    ],
    ['404', failed(404), 'This person is not among the people you manage any more.'],
    [
      '429 with Retry-After',
      failed(429, {}, { 'Retry-After': '42' }),
      'Too many changes in a short time. Try again in 42 seconds.',
    ],
    [
      '429 without Retry-After',
      failed(429),
      'Too many changes in a short time. Wait a moment, then try again.',
    ],
    [
      '503 erasure_incomplete',
      failed(503, { code: 'erasure_incomplete' }),
      'A module could not erase its data, so nothing else was deleted. Try again.',
    ],
    [
      '503 people_writes_busy',
      failed(503, { code: 'people_writes_busy' }, { 'Retry-After': '1' }),
      'Bosco is busy. Please try again in a moment.',
    ],
  ])('shows the message for a %s and keeps the confirm open', async (_case, answer, message) => {
    const user = await openConfirm();
    mocks.erase.mockResolvedValue(answer);

    await user.click(screen.getByRole('button', { name: 'Erase permanently' }));

    const confirm = screen.getByRole('group', { name: 'Erase Sam Doé?' });
    expect((await within(confirm).findByRole('alert')).textContent).toBe(message);
  });

  it('reloads the list on a 404', async () => {
    const user = await openConfirm();
    mocks.erase.mockResolvedValue(failed(404));

    await user.click(screen.getByRole('button', { name: 'Erase permanently' }));

    await waitFor(() => expect(mocks.people).toHaveBeenCalledTimes(2));
  });

  it('shows the shared message when the API cannot be reached', async () => {
    const user = await openConfirm();
    mocks.erase.mockRejectedValue(new TypeError('network'));

    await user.click(screen.getByRole('button', { name: 'Erase permanently' }));

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );
  });

  it('is labelled in French', async () => {
    await i18n.changeLanguage('fr');
    const user = userEvent.setup();
    await renderSam('Plus d’actions pour Sam Doé');

    const open = screen.getByRole('button', { name: 'Effacer toutes les données de Sam Doé' });
    await user.click(open);

    expect(screen.getByRole('group', { name: 'Effacer Sam Doé ?' })).toBeDefined();
  });
});
