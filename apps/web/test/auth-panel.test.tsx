import type { ApiPaths } from '@bosco/api-client';

import AuthPanel from '../src/auth-panel';
import { i18n } from '../src/i18n';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Account = ApiPaths['/api/auth/me']['get']['responses'][200]['content']['application/json'];
type MeResult = { data: Account | undefined; response: { status: number } };
type LogoutResult = { error: unknown; response: { status: number; ok: boolean } };

const account: Account = {
  id: '00000000-0000-4000-8000-000000000001',
  email: 'manager@example.com',
  displayName: 'Alex Martin',
  mode: 'google',
  personId: null,
};

const localManager: Account = {
  id: '00000000-0000-4000-8000-000000000002',
  email: 'manager@localhost',
  displayName: 'Local manager',
  mode: 'local',
  personId: null,
};

const mocks = vi.hoisted(() => ({
  get: vi.fn((): Promise<MeResult> =>
    Promise.resolve({ data: undefined, response: { status: 401 } }),
  ),
  post: vi.fn((): Promise<LogoutResult> =>
    Promise.resolve({ error: undefined, response: { status: 204, ok: true } }),
  ),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ GET: mocks.get, POST: mocks.post, use: vi.fn() }),
}));

function signedIn() {
  mocks.get.mockResolvedValue({ data: account, response: { status: 200 } });
}

describe('AuthPanel', () => {
  beforeEach(async () => {
    mocks.get.mockReset();
    mocks.get.mockResolvedValue({ data: undefined, response: { status: 401 } });
    mocks.post.mockReset();
    mocks.post.mockResolvedValue({ error: undefined, response: { status: 204, ok: true } });
    window.history.replaceState(null, '', '/');
    localStorage.clear();
    sessionStorage.clear();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
  });

  describe('sign-in link and the page to come back to', () => {
    // jsdom cannot navigate: stop the full-page navigation, keep the click handlers.
    const stopNavigation = (event: Event) => event.preventDefault();
    beforeEach(() => document.addEventListener('click', stopNavigation));
    afterEach(() => document.removeEventListener('click', stopNavigation));

    it('remembers the page the manager was on, to land there after Google', async () => {
      const user = userEvent.setup();
      window.history.replaceState(null, '', '/#teams');
      render(<AuthPanel />);

      await user.click(await screen.findByRole('link', { name: 'Sign in with Google' }));

      expect(sessionStorage.getItem('bosco.returnHash')).toBe('#teams');
    });

    it('still signs in when storage refuses the page: it only warns', async () => {
      const user = userEvent.setup();
      const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
      const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
        throw new Error('quota');
      });
      window.history.replaceState(null, '', '/#teams');
      render(<AuthPanel />);
      const link = await screen.findByRole('link', { name: 'Sign in with Google' });
      let thrown: unknown = null;
      const record = (event: ErrorEvent) => {
        thrown = event.error;
      };
      window.addEventListener('error', record);

      try {
        await user.click(link);
        expect(thrown).toBeNull();
        expect(warn).toHaveBeenCalledWith(
          expect.stringContaining('Browser storage unavailable'),
          expect.any(Error),
        );
      } finally {
        window.removeEventListener('error', record);
        setItem.mockRestore();
        warn.mockRestore();
      }
    });

    it('drops the older page when storage refuses to replace it', async () => {
      const user = userEvent.setup();
      const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
      sessionStorage.setItem('bosco.returnHash', '#people');
      const setItem = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
        throw new Error('quota');
      });
      window.history.replaceState(null, '', '/#teams');
      render(<AuthPanel />);

      try {
        await user.click(await screen.findByRole('link', { name: 'Sign in with Google' }));
      } finally {
        setItem.mockRestore();
        warn.mockRestore();
      }

      expect(sessionStorage.getItem('bosco.returnHash')).toBeNull();
    });

    it.each(['#//evil.example', '#people?x=1', ''])(
      'remembers nothing for %j, not a plain page of this app, and drops a stale one',
      async (hash) => {
        const user = userEvent.setup();
        sessionStorage.setItem('bosco.returnHash', '#people');
        window.history.replaceState(null, '', `/${hash}`);
        render(<AuthPanel />);

        await user.click(await screen.findByRole('link', { name: 'Sign in with Google' }));

        expect(sessionStorage.getItem('bosco.returnHash')).toBeNull();
      },
    );
  });

  it('local mode: shows the local manager, with no sign-in link or sign-out button', async () => {
    mocks.get.mockResolvedValue({ data: localManager, response: { status: 200 } });
    render(<AuthPanel />);

    expect(await screen.findByText('Working as Local manager (local mode)')).toBeDefined();
    expect(screen.queryByText(/manager@localhost/)).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('local mode is translated into French', async () => {
    await i18n.changeLanguage('fr');
    mocks.get.mockResolvedValue({ data: localManager, response: { status: 200 } });
    render(<AuthPanel />);

    expect(
      await screen.findByText('Vous travaillez en tant que Local manager (mode local)'),
    ).toBeDefined();
  });

  it('signed out: offers a sign-in link that navigates to the API login route', async () => {
    render(<AuthPanel />);

    const link = await screen.findByRole('link', { name: 'Sign in with Google' });
    expect(link.getAttribute('href')).toBe('/api/auth/login');
    expect(mocks.get).toHaveBeenCalledWith('/api/auth/me');
  });

  it('signed in: shows the manager and a sign-out button', async () => {
    signedIn();
    render(<AuthPanel />);

    expect(await screen.findByText(/Alex Martin/)).toBeDefined();
    expect(screen.getByText(/manager@example\.com/)).toBeDefined();
    expect(screen.getByRole('button', { name: 'Sign out' })).toBeDefined();
    expect(screen.queryByRole('link', { name: 'Sign in with Google' })).toBeNull();
  });

  it('signing out calls logout, then shows the signed-out state with focus on sign-in', async () => {
    signedIn();
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/auth/logout');
    const link = await screen.findByRole('link', { name: 'Sign in with Google' });
    expect(document.activeElement).toBe(link);
    expect(screen.getByRole('status').textContent).toBe('You are signed out.');
    expect(screen.queryByText(/Alex Martin/)).toBeNull();
  });

  it.each([false, true])(
    'arms the silent re-sign-in for Google, and disarms it before sign-out (everywhere: %s)',
    async (everywhere) => {
      signedIn();
      let markerDuringSignOut: string | null = 'unset';
      mocks.post.mockImplementation(() => {
        markerDuringSignOut = localStorage.getItem('bosco.googleSignedIn');
        return Promise.resolve({ error: undefined, response: { status: 204, ok: true } });
      });
      const user = userEvent.setup();
      render(<AuthPanel />);
      await screen.findByText(/Alex Martin/);
      expect(localStorage.getItem('bosco.googleSignedIn')).not.toBeNull();

      const name = everywhere ? 'Sign out everywhere' : 'Sign out';
      await user.click(screen.getByRole('button', { name }));

      await screen.findByRole('link', { name: 'Sign in with Google' });
      // Cleared before the call, so its 401 (session already gone) cannot re-sign the manager in.
      expect(markerDuringSignOut).toBeNull();
      expect(localStorage.getItem('bosco.googleSignedIn')).toBeNull();
    },
  );

  it('a failed sign-out keeps the silent re-sign-in for the manager still signed in', async () => {
    signedIn();
    mocks.post.mockResolvedValue({ error: {}, response: { status: 403, ok: false } });
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    await screen.findByRole('alert');
    expect(localStorage.getItem('bosco.googleSignedIn')).not.toBeNull();
  });

  it('local mode never arms the silent re-sign-in', async () => {
    mocks.get.mockResolvedValue({ data: localManager, response: { status: 200 } });
    render(<AuthPanel />);

    await screen.findByText(/Local manager/);
    expect(localStorage.getItem('bosco.googleSignedIn')).toBeNull();
  });

  it('a failed sign-out keeps the manager signed in and says so', async () => {
    signedIn();
    mocks.post.mockResolvedValue({ error: {}, response: { status: 403, ok: false } });
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    expect(await screen.findByRole('alert')).toBeDefined();
    expect(screen.getByRole('alert').textContent).toMatch(/could not sign you out/i);
    expect(screen.getByRole('button', { name: 'Sign out' })).toBeDefined();
  });

  it('a sign-out that cannot reach the API keeps the manager signed in', async () => {
    signedIn();
    mocks.post.mockRejectedValue(new Error('offline'));
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    expect((await screen.findByRole('alert')).textContent).toMatch(/could not sign you out/i);
  });

  it('signing out everywhere calls logout-everywhere, then shows the signed-out state', async () => {
    signedIn();
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Sign out everywhere' }));

    expect(mocks.post).toHaveBeenCalledWith('/api/auth/logout-everywhere');
    const link = await screen.findByRole('link', { name: 'Sign in with Google' });
    expect(document.activeElement).toBe(link);
    expect(screen.getByRole('status').textContent).toBe('You are signed out on every device.');
    expect(screen.queryByText(/Alex Martin/)).toBeNull();
  });

  it.each([
    [
      'a refusal',
      () => mocks.post.mockResolvedValue({ error: {}, response: { status: 401, ok: false } }),
    ],
    ['no network', () => mocks.post.mockRejectedValue(new Error('offline'))],
  ])('a sign-out everywhere that fails on %s keeps the manager signed in', async (_case, fail) => {
    signedIn();
    fail();
    const user = userEvent.setup();
    render(<AuthPanel />);

    await user.click(await screen.findByRole('button', { name: 'Sign out everywhere' }));

    expect((await screen.findByRole('alert')).textContent).toMatch(
      /could not sign you out on every device/i,
    );
    expect(screen.getByRole('button', { name: 'Sign out everywhere' })).toBeDefined();
  });

  it.each([
    [
      'a 401 (the sessions are already gone)',
      () => mocks.post.mockResolvedValue({ error: {}, response: { status: 401, ok: false } }),
    ],
    [
      'a lost response (the server committed the revocation)',
      () => {
        mocks.post.mockRejectedValue(new Error('connection reset'));
      },
    ],
  ])(
    'a sign-out everywhere that fails on %s shows signed out when the session is gone',
    async (_case, fail) => {
      signedIn();
      fail();
      const user = userEvent.setup();
      render(<AuthPanel />);
      const button = await screen.findByRole('button', { name: 'Sign out everywhere' });
      mocks.get.mockResolvedValue({ data: undefined, response: { status: 401 } });

      await user.click(button);

      expect(await screen.findByRole('link', { name: 'Sign in with Google' })).toBeDefined();
      expect(screen.queryByRole('alert')).toBeNull();
      expect(screen.queryByText(/Alex Martin/)).toBeNull();
    },
  );

  it('the sign-out everywhere button is translated into French', async () => {
    await i18n.changeLanguage('fr');
    signedIn();
    render(<AuthPanel />);

    expect(await screen.findByRole('button', { name: 'Se déconnecter partout' })).toBeDefined();
  });

  it.each([
    ['denied', /not allowed to sign in/],
    ['failed', /Sign-in failed\. Please try again/],
  ])('auth_error=%s: shows a short message and cleans the query string', async (code, message) => {
    window.history.replaceState(null, '', `/?auth_error=${code}&keep=1#top`);
    render(<AuthPanel />);

    expect((await screen.findByRole('alert')).textContent).toMatch(message);
    expect(window.location.search).toBe('?keep=1');
    expect(window.location.hash).toBe('#top');
    expect(await screen.findByRole('link', { name: 'Sign in with Google' })).toBeDefined();
  });

  it('ignores an unknown auth_error code but still cleans it', async () => {
    window.history.replaceState(null, '', '/?auth_error=<b>x</b>');
    render(<AuthPanel />);

    await screen.findByRole('link', { name: 'Sign in with Google' });
    expect(screen.queryByRole('alert')).toBeNull();
    expect(window.location.search).toBe('');
  });

  it('when the session check fails, says so and offers no sign-in (the mode is unknown)', async () => {
    mocks.get.mockRejectedValue(new Error('offline'));
    render(<AuthPanel />);

    expect((await screen.findByRole('alert')).textContent).toMatch(/could not check/i);
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('a refused sign-in message is not replaced by a failed session check', async () => {
    window.history.replaceState(null, '', '/?auth_error=denied');
    mocks.get.mockRejectedValue(new Error('offline'));
    render(<AuthPanel />);

    await waitFor(() => expect(screen.getByRole('status').textContent).toBe(''));
    expect(screen.getByRole('alert').textContent).toMatch(/not allowed to sign in/);
  });

  it('a non-401 error from the session check is reported, not taken as signed out', async () => {
    mocks.get.mockResolvedValue({ data: undefined, response: { status: 500 } });
    render(<AuthPanel />);

    expect((await screen.findByRole('alert')).textContent).toMatch(/could not check/i);
    expect(screen.queryByRole('link')).toBeNull();
  });

  it('is translated into French', async () => {
    await i18n.changeLanguage('fr');
    render(<AuthPanel />);

    expect(await screen.findByRole('link', { name: 'Se connecter avec Google' })).toBeDefined();
  });

  it('announces the session check while it runs', async () => {
    let resolve: (value: MeResult) => void = () => undefined;
    mocks.get.mockReturnValue(new Promise<MeResult>((r) => (resolve = r)));
    render(<AuthPanel />);

    expect(screen.getByRole('status').textContent).toMatch(/Checking your session/);
    resolve({ data: undefined, response: { status: 401 } });
    await waitFor(() => expect(screen.getByRole('status').textContent).toBe(''));
  });

  it('tells its parent which manager is signed in, or null', async () => {
    signedIn();
    const onAccountChange = vi.fn();
    const user = userEvent.setup();
    render(<AuthPanel onAccountChange={onAccountChange} />);

    await waitFor(() => expect(onAccountChange).toHaveBeenLastCalledWith(account));
    await user.click(screen.getByRole('button', { name: 'Sign out' }));
    await waitFor(() => expect(onAccountChange).toHaveBeenLastCalledWith(null));
  });
});
