import type { ApiPaths } from '@bosco/api-client';

import AuthPanel from '../src/auth-panel';
import { i18n } from '../src/i18n';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Account = ApiPaths['/api/auth/me']['get']['responses'][200]['content']['application/json'];
interface Result {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok: boolean; headers: Headers };
}

const PERSON_ID = '00000000-0000-4000-8000-000000000021';
const account: Account = {
  id: '00000000-0000-4000-8000-000000000001',
  email: 'manager@example.com',
  displayName: 'Alex Martin',
  mode: 'google',
  personId: PERSON_ID,
};
const file = new Blob(['{"person":{}}'], { type: 'application/json' });

const mocks = vi.hoisted(() => ({
  get: vi.fn<(path: string, options?: unknown) => Promise<Result>>(),
  erase: vi.fn<(path: string, options: unknown) => Promise<Result>>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    GET: (path: string, options?: unknown) => mocks.get(path, options),
    DELETE: (path: string, options: unknown) => mocks.erase(path, options),
    POST: vi.fn(),
    use: vi.fn(),
  }),
}));

function answer(status: number, data?: unknown, error: unknown = {}): Result {
  const ok = status < 300;
  return { data, error: ok ? undefined : error, response: { status, ok, headers: new Headers() } };
}

function me(signedInAs: Account | null) {
  mocks.get.mockImplementation((path) =>
    Promise.resolve(
      path === '/api/auth/me'
        ? signedInAs === null
          ? answer(401)
          : answer(200, signedInAs)
        : answer(200, file),
    ),
  );
}

describe('AuthPanel, my data', () => {
  beforeEach(async () => {
    mocks.get.mockReset();
    mocks.erase.mockReset();
    localStorage.clear();
    URL.createObjectURL = vi.fn(() => 'blob:export');
    URL.revokeObjectURL = vi.fn();
    vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined);
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('exports my own data through the person export', async () => {
    me(account);
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Export my data' }));

    expect(mocks.get).toHaveBeenCalledWith('/api/people/{id}/export', {
      params: { path: { id: PERSON_ID } },
      parseAs: 'blob',
    });
    expect(await screen.findByText('Data of Alex Martin downloaded.')).toBeDefined();
  });

  it('offers neither action when the account is linked to no person', async () => {
    me({ ...account, personId: null });
    render(<AuthPanel />);

    await screen.findByText(/Alex Martin/);
    expect(screen.queryByRole('button', { name: 'Export my data' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Delete my account and data' })).toBeNull();
  });

  it('local mode: offers the export, never the account deletion', async () => {
    me({ ...account, mode: 'local' });
    render(<AuthPanel />);

    expect(await screen.findByRole('button', { name: 'Export my data' })).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Delete my account and data' })).toBeNull();
  });

  it('asks to confirm, and Escape cancels without deleting anything', async () => {
    me(account);
    const user = userEvent.setup();
    render(<AuthPanel />);
    const open = await screen.findByRole('button', { name: 'Delete my account and data' });

    await user.click(open);
    const confirm = screen.getByRole('group', { name: 'Delete your account and all your data?' });
    expect(confirm.textContent).toContain('This cannot be undone.');
    expect(document.activeElement).toBe(within(confirm).getByRole('button', { name: 'Cancel' }));
    await user.keyboard('{Escape}');

    expect(screen.queryByRole('group')).toBeNull();
    expect(document.activeElement).toBe(open);
    expect(mocks.erase).not.toHaveBeenCalled();
  });

  it('deletes my account, then shows the signed-out state with no silent re-sign-in', async () => {
    me(account);
    const user = userEvent.setup();
    render(<AuthPanel />);
    await user.click(await screen.findByRole('button', { name: 'Delete my account and data' }));
    expect(localStorage.getItem('bosco.googleSignedIn')).not.toBeNull();
    mocks.erase.mockResolvedValue(answer(204));
    me(null);

    await user.click(screen.getByRole('button', { name: 'Delete permanently' }));

    expect(mocks.erase).toHaveBeenCalledWith('/api/people/{id}', {
      params: { path: { id: PERSON_ID } },
    });
    const link = await screen.findByRole('link', { name: 'Sign in with Google' });
    expect(document.activeElement).toBe(link);
    expect(screen.getByText('Your account and your data are deleted.')).toBeDefined();
    expect(screen.queryByText(/Alex Martin/)).toBeNull();
    expect(localStorage.getItem('bosco.googleSignedIn')).toBeNull();
  });

  it('says to hand my people over first on a 409', async () => {
    me(account);
    const user = userEvent.setup();
    render(<AuthPanel />);
    await user.click(await screen.findByRole('button', { name: 'Delete my account and data' }));
    mocks.erase.mockResolvedValue(answer(409, undefined, { code: 'still_manages' }));

    await user.click(screen.getByRole('button', { name: 'Delete permanently' }));

    expect((await screen.findByRole('alert')).textContent).toBe(
      'You still manage people: hand them over to another manager first.',
    );
    await waitFor(() => expect(screen.getByText(/Alex Martin/)).toBeDefined());
    expect(localStorage.getItem('bosco.googleSignedIn')).not.toBeNull();
  });

  it.each([
    ['a 404 (the account is already gone)', answer(404), 'Your account is already deleted.'],
    ['a 401 (the session is gone)', answer(401), 'Your session has ended.'],
  ])('keeps the silent re-sign-in off after %s', async (_case, refusal, message) => {
    me(account);
    const user = userEvent.setup();
    render(<AuthPanel />);
    await user.click(await screen.findByRole('button', { name: 'Delete my account and data' }));
    mocks.erase.mockResolvedValue(refusal);

    await user.click(screen.getByRole('button', { name: 'Delete permanently' }));

    expect((await screen.findByRole('alert')).textContent).toContain(message);
    expect(localStorage.getItem('bosco.googleSignedIn')).toBeNull();
  });

  it('keeps the silent re-sign-in off when the API cannot be reached', async () => {
    me(account);
    const user = userEvent.setup();
    render(<AuthPanel />);
    await user.click(await screen.findByRole('button', { name: 'Delete my account and data' }));
    mocks.erase.mockRejectedValue(new TypeError('network'));

    await user.click(screen.getByRole('button', { name: 'Delete permanently' }));

    await screen.findByRole('alert');
    expect(localStorage.getItem('bosco.googleSignedIn')).toBeNull();
  });

  it('is labelled in French', async () => {
    await i18n.changeLanguage('fr');
    me(account);
    render(<AuthPanel />);

    expect(await screen.findByRole('button', { name: 'Exporter mes données' })).toBeDefined();
    expect(
      screen.getByRole('button', { name: 'Supprimer mon compte et mes données' }),
    ).toBeDefined();
  });
});
