import { summariseOneOnOnes } from '../src/career/one-on-one-overview';
import TodayCards from '../src/career/today-cards';
import { i18n } from '../src/i18n';
import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

type Answer = { data?: unknown; error?: unknown; response: { status: number } };

const mocks = vi.hoisted(() => ({
  get: vi.fn<(path: string, options?: unknown) => Promise<Answer>>(),
}));

vi.mock('@bosco/api-client', () => ({
  createApiClient: () => ({ use: vi.fn(), GET: mocks.get }),
}));

const NOW = new Date('2026-12-01T10:00:00Z');
const DAY = 24 * 60 * 60 * 1000;
const ago = (days: number) => new Date(NOW.getTime() - days * DAY).toISOString();

const sam = { id: 'p-sam', displayName: 'Sam Doe', email: 'sam@example.com' };
const lee = { id: 'p-lee', displayName: 'Lee Roe', email: 'lee@example.com' };
const kim = { id: 'p-kim', displayName: 'Kim Poe', email: 'kim@example.com' };

const oneOnOne = (personId: string, scheduledAt: string, readOnly = false) => ({
  id: `${personId}-${scheduledAt}`,
  personId,
  scheduledAt,
  archivedAt: null,
  readOnly,
  actionItemCount: 0,
});

describe('summariseOneOnOnes', () => {
  it('lists upcoming 1:1s soonest first', () => {
    const overview = summariseOneOnOnes(
      [
        { person: sam, oneOnOnes: [oneOnOne(sam.id, ago(-3))] },
        { person: lee, oneOnOnes: [oneOnOne(lee.id, ago(-1))] },
      ],
      NOW,
    );
    expect(overview.upcoming.map(({ person }) => person.id)).toEqual([lee.id, sam.id]);
    expect(overview.attention).toEqual([]);
  });

  it('keeps each person’s latest past 1:1, oldest first', () => {
    const overview = summariseOneOnOnes(
      [
        { person: sam, oneOnOnes: [oneOnOne(sam.id, ago(2)), oneOnOne(sam.id, ago(20))] },
        { person: lee, oneOnOnes: [oneOnOne(lee.id, ago(10))] },
      ],
      NOW,
    );
    expect(overview.latest).toEqual([
      { person: lee, scheduledAt: ago(10) },
      { person: sam, scheduledAt: ago(2) },
    ]);
  });

  it('flags people without a 1:1 for 4 weeks or more, and never-met people first', () => {
    const overview = summariseOneOnOnes(
      [
        { person: sam, oneOnOnes: [oneOnOne(sam.id, ago(27))] },
        { person: lee, oneOnOnes: [oneOnOne(lee.id, ago(36))] },
        { person: kim, oneOnOnes: [] },
      ],
      NOW,
    );
    expect(overview.attention).toEqual([
      { person: kim, weeks: null },
      { person: lee, weeks: 5 },
    ]);
  });

  it('does not flag a person whose next 1:1 is already scheduled', () => {
    const overview = summariseOneOnOnes(
      [{ person: sam, oneOnOnes: [oneOnOne(sam.id, ago(60)), oneOnOne(sam.id, ago(-2))] }],
      NOW,
    );
    expect(overview.attention).toEqual([]);
  });

  it('ignores read-only 1:1s: they were held by another manager', () => {
    const overview = summariseOneOnOnes(
      [{ person: sam, oneOnOnes: [oneOnOne(sam.id, ago(1), true)] }],
      NOW,
    );
    expect(overview.latest).toEqual([]);
    expect(overview.attention).toEqual([{ person: sam, weeks: null }]);
  });
});

function answer(people: unknown[], lists: Record<string, unknown[]>) {
  mocks.get.mockImplementation((path: string, options?: unknown) => {
    if (path === '/api/people') return Promise.resolve({ data: people, response: { status: 200 } });
    const personId = (options as { params: { path: { personId: string } } }).params.path.personId;
    return Promise.resolve({ data: lists[personId], response: { status: 200 } });
  });
}

describe('TodayCards', () => {
  beforeEach(async () => {
    vi.useFakeTimers({ now: NOW, toFake: ['Date'] });
    mocks.get.mockReset();
    await i18n.changeLanguage('en');
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it('shows the upcoming 1:1s and who needs attention, with their source', async () => {
    answer([sam, lee], {
      [sam.id]: [oneOnOne(sam.id, ago(-2))],
      [lee.id]: [oneOnOne(lee.id, ago(36))],
    });
    render(<TodayCards />);

    const upcoming = await screen.findByRole('region', { name: 'Upcoming 1:1s' });
    const row = within(upcoming).getByRole('link', { name: /Sam Doe/ });
    // Each person opens their own page; "All people" opens the list.
    expect(row.getAttribute('href')).toBe('#person-p-sam');
    expect(within(upcoming).getByRole('link', { name: 'All people' }).getAttribute('href')).toBe(
      '#people',
    );

    const attention = screen.getByRole('region', { name: 'Needs your attention' });
    expect(within(attention).getByText('1 item')).toBeDefined();
    expect(
      within(attention)
        .getByRole('link', { name: /Lee Roe/ })
        .getAttribute('href'),
    ).toBe('#person-p-lee');
    expect(within(attention).getByText('No 1:1 with Lee Roe for 5 weeks.')).toBeDefined();
    expect(screen.getAllByText(/Source: your 1:1s in the career module/)).toHaveLength(2);
  });

  it('adds the open surveys missing answers to "Needs your attention"', async () => {
    answer([sam], { [sam.id]: [oneOnOne(sam.id, ago(-2))] });
    const climate = {
      id: 's-1',
      title: 'Team climate',
      state: 'open',
      counts: { recipients: 4, sent: 4, answered: 1, missing: 3 },
    } as never;
    render(<TodayCards surveys={[climate]} />);

    await screen.findByRole('region', { name: 'Upcoming 1:1s' });
    const attention = screen.getByRole('region', { name: 'Needs your attention' });
    expect(within(attention).getByText('1 item')).toBeDefined();
    expect(within(attention).getByText('Survey "Team climate": 3 answers missing.')).toBeDefined();
    expect(
      within(attention)
        .getByRole('link', { name: 'Go to Team climate in Surveys' })
        .getAttribute('href'),
    ).toBe('#surveys');
    expect(within(attention).queryByText('Nothing needs your attention.')).toBeNull();
  });

  it('says so when the surveys could not be read, keeping the 1:1 items', async () => {
    answer([sam], { [sam.id]: [oneOnOne(sam.id, ago(-2))] });
    render(<TodayCards surveys="failed" />);

    const attention = await screen.findByRole('region', { name: 'Needs your attention' });
    expect(await within(attention).findByRole('alert')).toHaveProperty(
      'textContent',
      'Your surveys could not be loaded.',
    );
  });

  it('keeps the survey rows when the 1:1s fail to load', async () => {
    mocks.get.mockResolvedValue({ error: {}, response: { status: 500 } });
    const climate = {
      id: 's-1',
      title: 'Team climate',
      state: 'open',
      counts: { recipients: 4, sent: 4, answered: 1, missing: 3 },
    } as never;
    render(<TodayCards surveys={[climate]} />);

    const attention = screen.getByRole('region', { name: 'Needs your attention' });
    expect(
      await within(attention).findByText('Survey "Team climate": 3 answers missing.'),
    ).toBeDefined();
    expect(within(attention).getByRole('alert')).toBeDefined();
  });

  it('falls back to the last 1:1s, oldest first, when none is upcoming', async () => {
    answer([sam, lee], {
      [sam.id]: [oneOnOne(sam.id, ago(2))],
      [lee.id]: [oneOnOne(lee.id, ago(9))],
    });
    render(<TodayCards />);

    const latest = await screen.findByRole('region', { name: 'Last 1:1s' });
    const names = within(latest)
      .getAllByRole('listitem')
      .map((item) => item.textContent);
    expect(names[0]).toMatch(/Lee Roe/);
    expect(names[1]).toMatch(/Sam Doe/);
    const attention = screen.getByRole('region', { name: 'Needs your attention' });
    expect(within(attention).getByText('Nothing needs your attention.')).toBeDefined();
  });

  it('says so when there is no 1:1 at all', async () => {
    answer([], {});
    render(<TodayCards />);

    expect(await screen.findByText(/No 1:1 yet/)).toBeDefined();
  });

  it('shows a loading state, then an error with a retry that works', async () => {
    mocks.get.mockRejectedValueOnce(new Error('offline'));
    render(<TodayCards />);

    expect(screen.getAllByText('Loading your 1:1s…').length).toBeGreaterThan(0);
    const alerts = await screen.findAllByRole('alert');
    expect(alerts[0]?.textContent).toBe('We could not load your 1:1s.');

    answer([sam], { [sam.id]: [oneOnOne(sam.id, ago(-1))] });
    await userEvent.click(screen.getAllByRole('button', { name: 'Try again' })[0] as HTMLElement);
    expect(await screen.findByRole('region', { name: 'Upcoming 1:1s' })).toBeDefined();
  });
});
