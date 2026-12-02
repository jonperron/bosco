import HomePage from '../src/home-page';
import { i18n } from '../src/i18n';
import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type GetResult = {
  data: { status: string; version: string; uptimeSeconds: number } | undefined;
  error: { message: string } | undefined;
};

const mocks = vi.hoisted(() => {
  const healthPayload = { status: 'ok', version: '0.0.1', uptimeSeconds: 12 };
  return {
    get: vi.fn((): Promise<GetResult> =>
      Promise.resolve({ data: healthPayload, error: undefined }),
    ),
  };
});

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({
    use: vi.fn(),
    GET: mocks.get,
  }),
}));

// The panel has its own tests (auth-panel.test.tsx); here only its placement matters.
const account = {
  id: '00000000-0000-4000-8000-000000000001',
  displayName: 'Alex Martin',
  email: 'manager@example.com',
  mode: 'google' as 'google' | 'local',
  personId: null,
};
vi.mock('../src/auth-panel', () => ({
  default: ({
    onAccountChange,
  }: {
    onAccountChange: (signedIn: typeof account | null) => void;
  }) => (
    <section aria-label="auth-panel">
      <button type="button" onClick={() => onAccountChange(account)}>
        mock sign-in
      </button>
      <button type="button" onClick={() => onAccountChange({ ...account, mode: 'local' })}>
        mock local mode
      </button>
      <button type="button" onClick={() => onAccountChange(null)}>
        mock sign-out
      </button>
    </section>
  ),
}));
// Same for the people panel (people-panel.test.tsx).
vi.mock('../src/people/people-panel', () => ({
  default: () => <section aria-label="people-panel" />,
}));
// And for the today cards (today.test.tsx).
vi.mock('../src/career/today-cards', () => ({
  default: () => <section aria-label="today-cards" />,
}));
// And for the plan builder (plan-builder.test.tsx).
vi.mock('../src/career/plan-builder-panel', () => ({
  default: () => <section aria-label="plan-builder" />,
}));
// And for the teams panel (teams-panel.test.tsx).
vi.mock('../src/teams/teams-panel', () => ({
  default: () => <section aria-label="teams-panel" />,
}));

describe('HomePage', () => {
  beforeEach(async () => {
    mocks.get.mockClear();
    window.localStorage.clear();
    document.documentElement.removeAttribute('lang');
    await i18n.changeLanguage('fr');
  });

  afterEach(() => {
    cleanup();
  });

  it('shows the page and a healthy service in French by default', async () => {
    render(<HomePage />);

    expect(screen.getByRole('heading', { name: 'Langue' })).toBeDefined();

    await waitFor(() => {
      expect(screen.getByText(/démarré il y a 12 s/)).toBeDefined();
    });
    expect(screen.getByText(/v0\.0\.1/)).toBeDefined();
  });

  it('shows the sign-in panel', async () => {
    render(<HomePage />);

    expect(screen.getByRole('region', { name: 'auth-panel' })).toBeDefined();
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();
  });

  it.each(['people-panel', 'teams-panel'])(
    'shows %s only while a manager is signed in',
    async (panel) => {
      const user = userEvent.setup();
      render(<HomePage />);

      expect(screen.queryByRole('region', { name: panel })).toBeNull();
      await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
      expect(screen.getByRole('region', { name: panel })).toBeDefined();
      await user.click(screen.getByRole('button', { name: 'mock sign-out' }));
      expect(screen.queryByRole('region', { name: panel })).toBeNull();
    },
  );

  it('links only to existing screens, people, teams and the key once signed in', async () => {
    const user = userEvent.setup();
    render(<HomePage />);

    const nav = screen.getByRole('navigation', { name: 'Navigation principale' });
    const home = within(nav).getByRole('link', { name: 'Accueil' });
    expect(home.getAttribute('aria-current')).toBe('page');
    expect(within(nav).getAllByRole('link')).toHaveLength(1);

    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    const people = within(nav).getByRole('link', { name: 'Mes personnes' });
    expect(people.getAttribute('href')).toBe('#people');
    const teams = within(nav).getByRole('link', { name: 'Équipes' });
    expect(teams.getAttribute('href')).toBe('#teams');
    const key = within(nav).getByRole('link', { name: 'Clé de chiffrement' });
    expect(key.getAttribute('href')).toBe('#encryption-key');
    expect(within(nav).getAllByRole('link')).toHaveLength(4);
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();
  });

  it('shows the bosco brand and hides every nav icon from assistive technology', async () => {
    const user = userEvent.setup();
    render(<HomePage />);
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));

    const nav = screen.getByRole('navigation', { name: 'Navigation principale' });
    expect(within(nav).getByText('bosco')).toBeDefined();
    const icons = nav.querySelectorAll('svg');
    // The brand anchor and one icon per link.
    expect(icons).toHaveLength(5);
    icons.forEach((icon) => expect(icon.getAttribute('aria-hidden')).toBe('true'));
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();
  });

  it('shows the signed-in manager at the bottom of the sidebar', async () => {
    const user = userEvent.setup();
    render(<HomePage />);
    const nav = screen.getByRole('navigation', { name: 'Navigation principale' });
    expect(within(nav).queryByText('Alex Martin')).toBeNull();

    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    expect(within(nav).getByText('Alex Martin')).toBeDefined();
    expect(within(nav).getByText('manager@example.com')).toBeDefined();
    expect(within(nav).getByText('AM').getAttribute('aria-hidden')).toBe('true');

    await user.click(screen.getByRole('button', { name: 'mock sign-out' }));
    expect(within(nav).queryByText('Alex Martin')).toBeNull();
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();
  });

  it('returns to the section the manager was on once signed in again', async () => {
    const user = userEvent.setup();
    window.sessionStorage.setItem('bosco.returnHash', '#teams');
    window.history.replaceState(null, '', '/');
    render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));

    await waitFor(() => {
      expect(window.location.hash).toBe('#teams');
    });
    expect(window.sessionStorage.getItem('bosco.returnHash')).toBeNull();
    window.history.replaceState(null, '', '/');
  });

  it('calls the health route through the typed client contract path', async () => {
    render(<HomePage />);

    await waitFor(() => {
      expect(mocks.get).toHaveBeenCalledWith('/api/health');
    });
  });

  it('switches the interface to English on demand, including the document language', async () => {
    const user = userEvent.setup();
    render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'English' }));

    expect(await screen.findByRole('heading', { name: 'Language' })).toBeDefined();
    expect(screen.queryByRole('heading', { name: 'Langue' })).toBeNull();
    expect(document.documentElement.getAttribute('lang')).toBe('en');
  });

  it('marks the active language for assistive technology', async () => {
    const user = userEvent.setup();
    render(<HomePage />);

    const french = screen.getByRole('button', { name: 'Français' });
    const english = screen.getByRole('button', { name: 'English' });
    expect(french.getAttribute('aria-pressed')).toBe('true');
    expect(english.getAttribute('aria-pressed')).toBe('false');

    await user.click(english);
    expect(english.getAttribute('aria-pressed')).toBe('true');
    expect(french.getAttribute('aria-pressed')).toBe('false');
  });

  it('remembers the language across a fresh render', async () => {
    const user = userEvent.setup();
    const { unmount } = render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'English' }));
    unmount();
    render(<HomePage />);

    expect(await screen.findByRole('heading', { name: 'Language' })).toBeDefined();
  });

  it('shows an error state when the health call fails', async () => {
    mocks.get.mockImplementationOnce(async () => ({
      data: undefined,
      error: { message: 'network down' },
    }));
    render(<HomePage />);

    expect(await screen.findByText(/Service indisponible/)).toBeDefined();
  });

  it('shows the error state also when the transport itself fails', async () => {
    mocks.get.mockRejectedValueOnce(new Error('offline'));
    render(<HomePage />);

    expect(await screen.findByText(/Service indisponible/)).toBeDefined();
  });
});

describe('HomePage today view', () => {
  beforeEach(async () => {
    vi.useFakeTimers({ now: new Date(2026, 11, 1, 9, 30), toFake: ['Date'] });
    await i18n.changeLanguage('fr');
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('shows the date and greets the signed-in manager by first name', async () => {
    const user = userEvent.setup();
    render(<HomePage />);

    expect(screen.getByText('mardi 1 décembre')).toBeDefined();
    expect(screen.getByRole('heading', { level: 1, name: 'Bonjour' })).toBeDefined();
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    expect(screen.getByRole('heading', { level: 1, name: 'Bonjour, Alex' })).toBeDefined();
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();
  });

  it('greets without a name in local mode: its account is a placeholder', async () => {
    const user = userEvent.setup();
    render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'mock local mode' }));
    expect(screen.getByRole('heading', { level: 1, name: 'Bonjour' })).toBeDefined();
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();
  });

  it('says good evening in English after six', async () => {
    vi.setSystemTime(new Date(2026, 11, 1, 19, 0));
    await i18n.changeLanguage('en');
    render(<HomePage />);

    expect(screen.getByText('Tuesday, December 1')).toBeDefined();
    expect(screen.getByRole('heading', { level: 1, name: 'Good evening' })).toBeDefined();
    expect(await screen.findByText(/up for 12 s/)).toBeDefined();
  });

  it.each([
    [['career'], true],
    [['example-notes'], false],
  ])('with modules %j, shows the 1:1 cards: %s', async (enabled, shown) => {
    mocks.get.mockImplementation(((path: string) =>
      Promise.resolve(
        path === '/api/modules'
          ? { data: { enabled }, error: undefined }
          : { data: { status: 'ok', version: '0.0.1', uptimeSeconds: 12 }, error: undefined },
      )) as never);
    const user = userEvent.setup();
    render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith('/api/modules'));
    if (shown) {
      expect(await screen.findByRole('region', { name: 'today-cards' })).toBeDefined();
    } else {
      expect(screen.queryByRole('region', { name: 'today-cards' })).toBeNull();
    }
    expect(screen.queryByRole('region', { name: 'plan-builder' }) !== null).toBe(shown);
    expect(screen.queryByRole('link', { name: 'Construire un plan' }) !== null).toBe(shown);
    await user.click(screen.getByRole('button', { name: 'mock sign-out' }));
    expect(screen.queryByRole('region', { name: 'today-cards' })).toBeNull();
  });
});

describe('HomePage modules', () => {
  it('asks which modules run only once signed in', async () => {
    render(<HomePage />);
    await screen.findByRole('button', { name: 'mock sign-in' });
    expect(mocks.get).not.toHaveBeenCalledWith('/api/modules');
    await userEvent.click(screen.getByRole('button', { name: 'mock sign-in' }));
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith('/api/modules'));
  });
});
