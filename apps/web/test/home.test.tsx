import HomePage from '../src/home-page';
import { i18n } from '../src/i18n';
import { act, cleanup, render, screen, waitFor, within } from '@testing-library/react';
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
// And for one person's page (people-panel.test.tsx): here, which person it was given.
vi.mock('../src/people/person-page', () => ({
  default: ({ personId }: { personId: string }) => (
    <section aria-label="person-page" data-person={personId} />
  ),
}));
// And for the today cards (today.test.tsx).
vi.mock('../src/career/today-cards', () => ({
  default: () => <section aria-label="today-cards" />,
}));
// And for the plan builder (plan-builder.test.tsx).
vi.mock('../src/career/plan-builder-panel', () => ({
  default: () => <section aria-label="plan-builder" />,
}));
// And for the tasks module's card and screen (tasks.test.tsx).
vi.mock('../src/tasks/today-tasks-card', () => ({
  default: () => <section aria-label="today-tasks" />,
}));
vi.mock('../src/tasks/tasks-panel', () => ({
  default: () => <section aria-label="tasks-panel" />,
}));
// And for the surveys screen (surveys.test.tsx).
vi.mock('../src/surveys/surveys-panel', () => ({
  default: () => <section aria-label="surveys-panel" />,
}));
// And for the budget module's card and screen (budget.test.tsx).
vi.mock('../src/budget/renewals-card', () => ({
  default: () => <section aria-label="budget-renewals" />,
}));
vi.mock('../src/budget/budget-panel', () => ({
  default: () => <section aria-label="budget-panel" />,
}));
// And for the dora module's screen (dora.test.tsx).
vi.mock('../src/dora/dora-panel', () => ({
  default: () => <section aria-label="dora-panel" />,
}));
// And for the feeds module's card and screen (feeds.test.tsx).
vi.mock('../src/feeds/unread-card', () => ({
  default: () => <section aria-label="feeds-unread" />,
}));
vi.mock('../src/feeds/feeds-panel', () => ({
  default: () => <section aria-label="feeds-panel" />,
}));
// And for the teams panel (teams-panel.test.tsx).
vi.mock('../src/teams/teams-panel', () => ({
  default: () => <section aria-label="teams-panel" />,
}));

/** Follows a link to another page: sets the hash and waits for the browser's hashchange. */
async function goTo(hash: string): Promise<void> {
  // The same hash fires no hashchange: waiting for one would hang.
  if (window.location.hash === hash) throw new Error(`already on ${hash}`);
  await act(async () => {
    const changed = new Promise((resolve) =>
      window.addEventListener('hashchange', resolve, { once: true }),
    );
    window.location.hash = hash;
    await changed;
  });
}

/** Every render starts on the home page, with no hash. */
beforeEach(() => {
  window.history.replaceState(null, '', '/');
});

/** The health line is async: waiting on its call keeps its update inside the test. */
async function healthLoaded(): Promise<void> {
  await waitFor(() => expect(mocks.get).toHaveBeenCalledWith('/api/health'));
}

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

  it.each([
    ['#people', 'people-panel'],
    ['#teams', 'teams-panel'],
  ])('%s shows %s alone, and only to a signed-in manager', async (hash, panel) => {
    const user = userEvent.setup();
    window.history.replaceState(null, '', `/${hash}`);
    render(<HomePage />);

    expect(screen.queryByRole('region', { name: panel })).toBeNull();
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    expect(screen.getByRole('region', { name: panel })).toBeDefined();
    expect(screen.getByRole('heading', { level: 1 }).className).toBe('visually-hidden');
    for (const other of ['people-panel', 'teams-panel', 'today-cards'].filter((p) => p !== panel)) {
      expect(screen.queryByRole('region', { name: other })).toBeNull();
    }
    // The sign-in card stays mounted, only hidden, and the settings are on their own page.
    expect(screen.queryByRole('region', { name: 'auth-panel' })).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Langue' })).toBeNull();
    await healthLoaded();
  });

  it('puts the account, the key, language and health on the settings page', async () => {
    const user = userEvent.setup();
    render(<HomePage />);
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    expect(screen.queryByRole('region', { name: 'auth-panel' })).toBeNull();

    await goTo('#settings');
    expect(screen.getByRole('heading', { level: 1, name: 'Paramètres' })).toBeDefined();
    expect(screen.getByRole('region', { name: 'auth-panel' })).toBeDefined();
    expect(screen.getByRole('heading', { name: 'Langue' })).toBeDefined();
    expect(screen.getByRole('heading', { name: 'Clé de chiffrement' })).toBeDefined();
    expect(await screen.findByText(/démarré il y a 12 s/)).toBeDefined();

    // Signing out there leaves the people page unreachable.
    await user.click(screen.getByRole('button', { name: 'mock sign-out' }));
    await goTo('#people');
    expect(screen.queryByRole('region', { name: 'people-panel' })).toBeNull();
    expect(screen.getByRole('region', { name: 'auth-panel' })).toBeDefined();
  });

  it('keeps the old #encryption-key link working: it opens the settings page', async () => {
    const user = userEvent.setup();
    window.history.replaceState(null, '', '/#encryption-key');
    render(<HomePage />);
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));

    expect(screen.getByRole('heading', { level: 1, name: 'Paramètres' })).toBeDefined();
    await healthLoaded();
  });

  it('moves focus to the heading of each new page, not on the first one', async () => {
    const user = userEvent.setup();
    render(<HomePage />);
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    expect(document.activeElement).not.toBe(screen.getByRole('heading', { level: 1 }));

    await goTo('#teams');
    expect(document.activeElement).toBe(screen.getByRole('heading', { level: 1 }));
    await healthLoaded();
  });

  it('opens one person on their own page, under People in the sidebar', async () => {
    const user = userEvent.setup();
    const sam = '00000000-0000-4000-8000-000000000011';
    window.history.replaceState(null, '', `/#person-${sam}`);
    render(<HomePage />);
    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));

    const page = screen.getByRole('region', { name: 'person-page' });
    expect(page.getAttribute('data-person')).toBe(sam);
    expect(screen.queryByRole('region', { name: 'people-panel' })).toBeNull();
    expect(screen.getByRole('heading', { level: 1, name: 'Fiche de la personne' })).toBeDefined();
    const nav = screen.getByRole('navigation', { name: 'Navigation principale' });
    const people = within(nav).getByRole('link', { name: 'Mes personnes' });
    expect(people.getAttribute('aria-current')).toBe('page');

    await goTo('#people');
    expect(screen.getByRole('region', { name: 'people-panel' })).toBeDefined();
    expect(screen.queryByRole('region', { name: 'person-page' })).toBeNull();
    await healthLoaded();
  });

  it('links only to existing screens, marking the one on screen', async () => {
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
    const settings = within(nav).getByRole('link', { name: 'Paramètres' });
    expect(settings.getAttribute('href')).toBe('#settings');
    expect(within(nav).getAllByRole('link')).toHaveLength(4);

    await goTo('#teams');
    expect(teams.getAttribute('aria-current')).toBe('page');
    expect(home.getAttribute('aria-current')).toBeNull();
    await healthLoaded();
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
    await healthLoaded();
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

    await goTo('#settings');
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
    await healthLoaded();
  });

  it('greets without a name in local mode: its account is a placeholder', async () => {
    const user = userEvent.setup();
    render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'mock local mode' }));
    expect(screen.getByRole('heading', { level: 1, name: 'Bonjour' })).toBeDefined();
    await healthLoaded();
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
    expect(screen.queryByRole('link', { name: 'Construire un plan' }) !== null).toBe(shown);
    // Without the module, #plan-builder names no page: it falls back to the today view.
    await goTo('#plan-builder');
    expect(screen.queryByRole('region', { name: 'plan-builder' }) !== null).toBe(shown);
    expect(screen.queryByRole('region', { name: 'today-cards' })).toBeNull();
    await goTo('#settings');
    await user.click(screen.getByRole('button', { name: 'mock sign-out' }));
    await goTo('#home');
    expect(screen.queryByRole('region', { name: 'today-cards' })).toBeNull();
  });
});

describe('HomePage plan builder page', () => {
  afterEach(cleanup);

  it('opens on #plan-builder without passing through home while modules load', async () => {
    let enable: (value: unknown) => void = () => undefined;
    mocks.get.mockImplementation(((path: string) =>
      path === '/api/modules'
        ? new Promise((resolve) => {
            enable = resolve;
          })
        : Promise.resolve({
            data: { status: 'ok', version: '0.0.1', uptimeSeconds: 12 },
            error: undefined,
          })) as never);
    const user = userEvent.setup();
    window.history.replaceState(null, '', '/#plan-builder');
    render(<HomePage />);

    await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
    const heading = screen.getByRole('heading', { level: 1, name: 'Construire un plan' });
    expect(screen.queryByRole('region', { name: 'plan-builder' })).toBeNull();
    // Not a blank page while the module list is on its way.
    expect(screen.getByRole('status').textContent).toBe('Chargement des parcours de carrière…');

    await act(async () => enable({ data: { enabled: ['career'] }, error: undefined }));
    expect(await screen.findByRole('region', { name: 'plan-builder' })).toBeDefined();
    expect(screen.queryByRole('region', { name: 'today-cards' })).toBeNull();
    // Signing in swapped the sign-in screen for this page: focus followed.
    expect(document.activeElement).toBe(heading);
  });

  it.each([
    [['tasks'], true],
    [['career'], false],
  ])('with modules %j, shows the tasks card and screen: %s', async (enabled, shown) => {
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
    if (shown) await screen.findByRole('region', { name: 'today-tasks' });
    expect(screen.queryByRole('region', { name: 'today-tasks' }) !== null).toBe(shown);
    expect(screen.queryByRole('link', { name: /^Tâches$/ }) !== null).toBe(shown);
    // The screen is its own page; without the module #tasks falls back to the today view.
    await goTo('#tasks');
    expect(screen.queryByRole('region', { name: 'tasks-panel' }) !== null).toBe(shown);
    expect(screen.queryByRole('region', { name: 'today-tasks' })).toBeNull();
  });

  it.each([
    [['budget'], true],
    [['tasks'], false],
  ])('with modules %j, shows the budget card and screen: %s', async (enabled, shown) => {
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
    if (shown) await screen.findByRole('region', { name: 'budget-renewals' });
    expect(screen.queryByRole('region', { name: 'budget-renewals' }) !== null).toBe(shown);
    expect(screen.queryByRole('link', { name: /^Budget$/ }) !== null).toBe(shown);
    // Without the module, #budget falls back to the today view.
    await goTo('#budget');
    expect(screen.queryByRole('region', { name: 'budget-panel' }) !== null).toBe(shown);
    expect(screen.queryByRole('region', { name: 'budget-renewals' })).toBeNull();
  });
  it.each([
    [['dora'], true],
    [['budget'], false],
  ])('with modules %j, shows the DORA screen: %s', async (enabled, shown) => {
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
    if (shown) await screen.findByRole('link', { name: /^DORA$/ });
    expect(screen.queryByRole('link', { name: /^DORA$/ }) !== null).toBe(shown);
    // Without the module, #dora falls back to the today view.
    await goTo('#dora');
    expect(screen.queryByRole('region', { name: 'dora-panel' }) !== null).toBe(shown);
    // The page title is DORA only on the DORA page; the fallback keeps the today greeting.
    expect(screen.getByRole('heading', { level: 1 }).textContent === 'DORA').toBe(shown);
  });

  it.each([
    [['feeds'], true],
    [['budget'], false],
  ])('with modules %j, shows the feeds card and screen: %s', async (enabled, shown) => {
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
    if (shown) await screen.findByRole('region', { name: 'feeds-unread' });
    expect(screen.queryByRole('region', { name: 'feeds-unread' }) !== null).toBe(shown);
    expect(screen.queryByRole('link', { name: /^(Veille|Feeds)$/ }) !== null).toBe(shown);
    // Without the module, #feeds falls back to the today view.
    await goTo('#feeds');
    expect(screen.queryByRole('region', { name: 'feeds-panel' }) !== null).toBe(shown);
    // Not a blank page either: the today view greets the manager instead of the feeds title.
    expect(screen.getByRole('heading', { level: 1 }).textContent).toMatch(
      shown ? /^Veille$/ : /, Alex$/,
    );
    expect(screen.queryByRole('region', { name: 'feeds-unread' })).toBeNull();
  });
});

describe('HomePage surveys', () => {
  afterEach(cleanup);

  const survey = (state: string, missing: number, title: string) => ({
    id: `s-${title}`,
    title,
    state,
    counts: { recipients: 4, sent: 4, answered: 4 - missing, missing },
  });

  it.each([
    [['surveys'], true],
    [['tasks'], false],
  ])(
    'with modules %j, lists open surveys missing answers and the screen: %s',
    async (enabled, shown) => {
      mocks.get.mockImplementation(((path: string) =>
        Promise.resolve(
          path === '/api/modules'
            ? { data: { enabled }, error: undefined }
            : path === '/api/modules/surveys/surveys'
              ? {
                  data: [
                    survey('open', 2, 'Climat'),
                    survey('open', 0, 'Complet'),
                    survey('draft', 4, 'Brouillon'),
                  ],
                  error: undefined,
                }
              : { data: { status: 'ok', version: '0.0.1', uptimeSeconds: 12 }, error: undefined },
        )) as never);
      const user = userEvent.setup();
      render(<HomePage />);

      await user.click(screen.getByRole('button', { name: 'mock sign-in' }));
      await waitFor(() => expect(mocks.get).toHaveBeenCalledWith('/api/modules'));
      if (shown) {
        // Career is off: "Needs your attention" stands alone, with the survey only.
        const card = await screen.findByRole('region', { name: 'À traiter' });
        expect(
          within(card).getByText('Questionnaire « Climat » : 2 réponses manquantes.'),
        ).toBeDefined();
        expect(within(card).queryByText(/Complet|Brouillon/)).toBeNull();
        expect(
          within(card).getByRole('link', { name: 'Aller à Climat dans Questionnaires' }),
        ).toBeDefined();
      } else {
        expect(mocks.get).not.toHaveBeenCalledWith('/api/modules/surveys/surveys');
      }
      expect(screen.queryByRole('link', { name: 'Questionnaires' }) !== null).toBe(shown);
      await goTo('#surveys');
      expect(screen.queryByRole('region', { name: 'surveys-panel' }) !== null).toBe(shown);
      if (shown) {
        expect(
          screen.getByRole('link', { name: 'Questionnaires' }).getAttribute('aria-current'),
        ).toBe('page');
      }
    },
  );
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
