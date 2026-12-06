import { cleanup, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Feed, Item } from '../src/feeds/feeds-api';
import { REFRESH_FOLLOW_UP_MS } from '../src/feeds/feed-manager';
import FeedsPanel from '../src/feeds/feeds-panel';
import UnreadCard from '../src/feeds/unread-card';
import { i18n } from '../src/i18n';

type Answer = {
  data?: unknown;
  error?: unknown;
  response: { status: number; ok?: boolean; headers: Headers };
};
type Call = (path: string, options?: unknown) => Promise<Answer>;

const mocks = vi.hoisted(() => ({
  get: vi.fn<Call>(),
  post: vi.fn<Call>(),
  patch: vi.fn<Call>(),
  del: vi.fn<Call>(),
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

const BASE = '/api/modules/feeds';

const feed = (fields: Partial<Feed>): Feed => ({
  id: 'f-1',
  url: 'https://blog.example.com/feed.xml',
  title: 'Example blog',
  paused: false,
  lastFetchedAt: '2026-12-05T09:00:00Z',
  lastError: null,
  lastErrorStatus: null,
  unreadCount: 2,
  createdAt: '2026-12-01T09:00:00Z',
  ...fields,
});

const item = (fields: Partial<Item>): Item => ({
  id: 'i-1',
  feedId: 'f-1',
  feedTitle: 'Example blog',
  title: 'Release notes',
  link: 'https://blog.example.com/release',
  publishedAt: '2026-12-05T08:00:00Z',
  summary: 'What changed.',
  readAt: null,
  ...fields,
});

const ok = (data?: unknown, status = 200): Answer => ({
  data,
  response: { status, ok: true, headers: new Headers() },
});
const refused = (status: number, error?: unknown, headers = new Headers()): Answer => ({
  error,
  response: { status, ok: false, headers },
});

/** Answers the reads: the feeds, and the unread items of the feed asked (all by default). */
function answer(feeds: Feed[], items: Item[]) {
  mocks.get.mockImplementation((path, options) => {
    if (path === `${BASE}/feeds`) return Promise.resolve(ok(feeds));
    if (path === `${BASE}/items`) {
      const query = (options as { params: { query: { feed?: string } } }).params.query;
      const shown = query.feed === undefined ? items : items.filter((i) => i.feedId === query.feed);
      return Promise.resolve(ok(shown));
    }
    return Promise.resolve(refused(404));
  });
}

const bodyOf = (mock: typeof mocks.post, path: string) =>
  (
    [...mock.mock.calls].reverse().find(([called]) => called === path)?.[1] as
      { body: unknown } | undefined
  )?.body;

beforeEach(async () => {
  for (const mock of Object.values(mocks)) mock.mockReset();
  await i18n.changeLanguage('en');
});

afterEach(cleanup);

describe('FeedsPanel reading view', () => {
  it('shows a loading state, an error with a working retry, the empty state', async () => {
    mocks.get.mockResolvedValue(refused(500));
    render(<FeedsPanel />);
    expect(screen.getByRole('status').textContent).toBe('Loading your feeds…');
    expect((await screen.findByRole('alert')).textContent).toBe(
      'Something went wrong. Please try again.',
    );

    answer([], []);
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(
      await screen.findByText('Follow a feed below to read its new items here.'),
    ).toBeDefined();
    expect(screen.getByText('You follow no feed yet.')).toBeDefined();
  });

  it('lists unread items with a safe new-tab link and the summary as text', async () => {
    answer(
      [feed({})],
      [
        item({ summary: '<img src=x onerror=alert(1)> plain' }),
        item({ id: 'i-2', title: 'No link', link: null, publishedAt: null }),
        item({ id: 'i-3', title: 'Script link', link: 'javascript:alert(1)' }),
      ],
    );
    render(<FeedsPanel />);

    const first = await screen.findByRole('article', { name: 'Release notes' });
    const link = within(first).getByRole('link', { name: 'Release notes' });
    expect(link.getAttribute('href')).toBe('https://blog.example.com/release');
    expect(link.getAttribute('target')).toBe('_blank');
    expect(link.getAttribute('rel')).toBe('noopener noreferrer');
    expect(within(first).getByText('<img src=x onerror=alert(1)> plain')).toBeDefined();
    expect(first.querySelector('img')).toBeNull();

    expect(within(screen.getByRole('article', { name: 'No link' })).queryByRole('link')).toBeNull();
    const script = screen.getByRole('article', { name: 'Script link' });
    expect(within(script).queryByRole('link')).toBeNull();
    expect(mocks.get).toHaveBeenCalledWith(`${BASE}/items`, {
      params: { query: { unread: true } },
    });
  });

  it('filters by feed, marks one item read, then all of the feed', async () => {
    const feeds = [feed({}), feed({ id: 'f-2', title: 'Changelog', unreadCount: 2 })];
    const items = [
      item({}),
      item({ id: 'i-2', feedId: 'f-2', title: 'v2 is out' }),
      item({ id: 'i-3', feedId: 'f-2', title: 'v2.1 is out' }),
    ];
    answer(feeds, items);
    mocks.post.mockResolvedValue(ok({ marked: 1 }));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);
    await screen.findByRole('article', { name: 'v2 is out' });

    await user.selectOptions(screen.getByLabelText('Feed'), 'Changelog (2)');
    await waitFor(() =>
      expect(screen.queryByRole('article', { name: 'Release notes' })).toBeNull(),
    );
    expect(mocks.get).toHaveBeenLastCalledWith(`${BASE}/items`, {
      params: { query: { feed: 'f-2', unread: true } },
    });

    // Marked read, the item leaves the list once it reloads.
    answer(
      feeds,
      items.filter((each) => each.id !== 'i-2'),
    );
    await user.click(screen.getByRole('button', { name: 'Mark v2 is out read' }));
    expect(bodyOf(mocks.post, `${BASE}/items/read`)).toEqual({ ids: ['i-2'] });
    await waitFor(() => expect(screen.queryByRole('article', { name: 'v2 is out' })).toBeNull());
    expect(screen.getByRole('article', { name: 'v2.1 is out' })).toBeDefined();

    await user.click(await screen.findByRole('button', { name: 'Mark all of Changelog read' }));
    expect(bodyOf(mocks.post, `${BASE}/items/read`)).toEqual({ feed: 'f-2' });
  });

  it('keeps the feed picked during a feed write: its late reload follows the new pick', async () => {
    const feeds = [feed({}), feed({ id: 'f-2', title: 'Changelog', unreadCount: 1 })];
    answer(feeds, [item({}), item({ id: 'i-2', feedId: 'f-2', title: 'v2 is out' })]);
    let finish: (answer: Answer) => void = () => undefined;
    mocks.patch.mockReturnValue(new Promise((resolve) => (finish = resolve)));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);
    await screen.findByRole('article', { name: 'Release notes' });

    await user.click(screen.getByRole('button', { name: 'Pause Example blog' }));
    await user.selectOptions(screen.getByLabelText('Feed'), 'Changelog (1)');
    await waitFor(() =>
      expect(screen.queryByRole('article', { name: 'Release notes' })).toBeNull(),
    );
    finish(ok(feed({ paused: true })));
    await waitFor(() => expect(mocks.patch).toHaveBeenCalled());
    await waitFor(() =>
      expect(mocks.get).toHaveBeenLastCalledWith(`${BASE}/items`, {
        params: { query: { feed: 'f-2', unread: true } },
      }),
    );
    expect(await screen.findByRole('article', { name: 'v2 is out' })).toBeDefined();
    expect(screen.queryByRole('article', { name: 'Release notes' })).toBeNull();
  });

  it('marks every shown item read when no feed is picked', async () => {
    answer([feed({})], [item({}), item({ id: 'i-2', title: 'Second' })]);
    mocks.post.mockResolvedValue(ok({ marked: 2 }));
    render(<FeedsPanel />);
    await userEvent.click(await screen.findByRole('button', { name: 'Mark all read' }));
    expect(bodyOf(mocks.post, `${BASE}/items/read`)).toEqual({ ids: ['i-1', 'i-2'] });
  });

  it('says a mark failed, and forgets it once another feed is picked', async () => {
    answer([feed({})], [item({})]);
    mocks.post.mockResolvedValue(refused(404, { code: 'feed_not_found' }));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);
    await user.click(await screen.findByRole('button', { name: 'Mark Release notes read' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'This feed is not among yours any more.',
    );
    await user.selectOptions(screen.getByLabelText('Feed'), 'Example blog (2)');
    expect(screen.queryByRole('alert')).toBeNull();
  });
});

describe('FeedsPanel feed management', () => {
  it.each([
    [422, { code: 'not_a_feed' }, 'No RSS, Atom or JSON feed was found at this address.'],
    [422, { code: 'forbidden_address' }, /private or local network/],
    [422, { code: 'http_status', status: 410 }, 'The site answered with an error (HTTP 410).'],
    [409, { code: 'feed_exists' }, 'You already follow this feed.'],
    [409, { code: 'too_many_feeds' }, /most feeds allowed/],
    [422, { code: 'invalid_url' }, 'This is not a valid web address.'],
    [422, { code: 'insecure_redirect' }, /from https to http/],
    [422, { code: 'too_many_redirects' }, 'The site redirected too many times.'],
    [422, { code: 'too_large' }, 'The feed is too large.'],
    [422, { code: 'timeout' }, 'The site took too long to answer.'],
    [422, { code: 'network' }, 'The site could not be reached.'],
    [503, { code: 'people_writes_busy' }, /Bosco is busy/],
    [401, { code: 'manager_gone' }, 'Sign in to see your feeds.'],
    [400, undefined, /must start with http/],
  ])('adding a feed refused with %i %j says why', async (status, error, message) => {
    answer([], []);
    mocks.post.mockResolvedValue(refused(status, error));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);
    const form = await screen.findByRole('form', { name: 'Follow a feed' });
    await user.type(within(form).getByLabelText(/Feed address/), 'https://bad.example.com/');
    await user.click(within(form).getByRole('button', { name: 'Follow' }));
    expect((await screen.findByRole('alert')).textContent).toMatch(message);
    expect(within(form).getByLabelText(/Feed address/)).toHaveProperty(
      'value',
      'https://bad.example.com/',
    );
  });

  it('adds a feed by address and clears the field', async () => {
    answer([], []);
    mocks.post.mockResolvedValue(ok(feed({}), 201));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);
    const field = await screen.findByLabelText(/Feed address/);
    await user.type(field, ' https://blog.example.com/feed.xml ');
    await user.click(screen.getByRole('button', { name: 'Follow' }));
    expect(bodyOf(mocks.post, `${BASE}/feeds`)).toEqual({
      url: 'https://blog.example.com/feed.xml',
    });
    expect((await screen.findByRole('status')).textContent).toBe('Feed added.');
    expect(field).toHaveProperty('value', '');
  });

  it('shows the last error and the pause, renames, pauses, resumes and refreshes', async () => {
    answer(
      [
        feed({ lastError: 'http_status', lastErrorStatus: 503, lastFetchedAt: null }),
        feed({ id: 'f-2', title: 'Paused one', paused: true, lastError: 'timeout' }),
      ],
      [],
    );
    mocks.patch.mockResolvedValue(ok(feed({})));
    mocks.post.mockResolvedValue(ok(feed({}), 202));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);

    const list = await screen.findByRole('region', { name: 'Your feeds' });
    const first = within(list).getByRole('listitem', { name: 'Example blog' });
    expect(within(first).getByText(/Never fetched/)).toBeDefined();
    expect(
      within(first).getByText('Last fetch failed: The site answered with an error (HTTP 503).'),
    ).toBeDefined();
    const paused = within(list).getByRole('listitem', { name: 'Paused one' });
    expect(within(paused).getByText(/^Paused ·/)).toBeDefined();
    expect(within(paused).getByText(/took too long/)).toBeDefined();
    expect(within(paused).queryByRole('button', { name: /Refresh/ })).toBeNull();

    await user.click(within(first).getByRole('button', { name: 'Rename Example blog' }));
    const rename = within(first).getByRole('form', { name: 'Rename Example blog' });
    const title = within(rename).getByLabelText('Title');
    await user.clear(title);
    await user.type(title, 'My blog');
    expect(document.activeElement).toBe(title);
    await user.click(within(rename).getByRole('button', { name: 'Save' }));
    expect(bodyOf(mocks.patch, `${BASE}/feeds/{id}`)).toEqual({ title: 'My blog' });
    await waitFor(() =>
      expect(document.activeElement).toBe(
        within(first).getByRole('button', { name: 'Rename Example blog' }),
      ),
    );
    expect(mocks.patch).toHaveBeenLastCalledWith(`${BASE}/feeds/{id}`, {
      params: { path: { id: 'f-1' } },
      body: { title: 'My blog' },
    });

    await user.click(await within(first).findByRole('button', { name: 'Pause Example blog' }));
    expect(bodyOf(mocks.patch, `${BASE}/feeds/{id}`)).toEqual({ paused: true });
    await user.click(within(paused).getByRole('button', { name: 'Resume Paused one' }));
    expect(bodyOf(mocks.patch, `${BASE}/feeds/{id}`)).toEqual({ paused: false });

    await user.click(within(first).getByRole('button', { name: 'Refresh Example blog now' }));
    expect(mocks.post).toHaveBeenLastCalledWith(`${BASE}/feeds/{id}/refresh`, {
      params: { path: { id: 'f-1' } },
    });
    expect((await screen.findByRole('status')).textContent).toMatch(/Refresh queued/);
  });

  it('looks again for the fetched items a moment after a refresh is queued', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      answer([feed({})], []);
      mocks.post.mockResolvedValue(ok(feed({}), 202));
      const user = userEvent.setup({ delay: null, advanceTimers: vi.advanceTimersByTime });
      render(<FeedsPanel />);
      await user.click(await screen.findByRole('button', { name: 'Refresh Example blog now' }));
      await screen.findByText(/Refresh queued/);
      const before = mocks.get.mock.calls.filter(([path]) => path === `${BASE}/items`).length;

      answer([feed({ unreadCount: 1 })], [item({})]);
      await vi.advanceTimersByTimeAsync(REFRESH_FOLLOW_UP_MS);
      expect(await screen.findByRole('article', { name: 'Release notes' })).toBeDefined();
      const after = mocks.get.mock.calls.filter(([path]) => path === `${BASE}/items`).length;
      expect(after).toBe(before + 1);
    } finally {
      vi.useRealTimers();
    }
  });

  it('says how long to wait when a refresh comes too soon', async () => {
    answer([feed({})], []);
    mocks.post.mockResolvedValue(
      refused(429, { code: 'refresh_too_soon' }, new Headers({ 'Retry-After': '42' })),
    );
    render(<FeedsPanel />);
    await userEvent.click(await screen.findByRole('button', { name: 'Refresh Example blog now' }));
    expect((await screen.findByRole('alert')).textContent).toBe(
      'This feed was refreshed less than a minute ago. Try again in 42 seconds.',
    );
  });

  it('deletes a feed only after a confirmation, and Cancel keeps it', async () => {
    answer([feed({})], []);
    mocks.del.mockResolvedValue(ok(undefined, 204));
    const user = userEvent.setup({ delay: null });
    render(<FeedsPanel />);

    await user.click(await screen.findByRole('button', { name: 'Delete Example blog' }));
    const confirm = screen.getByRole('group', { name: 'Delete Example blog?' });
    expect(document.activeElement).toBe(within(confirm).getByRole('button', { name: 'Cancel' }));
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('group', { name: 'Delete Example blog?' })).toBeNull();
    expect(mocks.del).not.toHaveBeenCalled();

    await user.click(screen.getByRole('button', { name: 'Delete Example blog' }));
    await user.click(screen.getByRole('button', { name: 'Delete the feed' }));
    expect(mocks.del).toHaveBeenCalledWith(`${BASE}/feeds/{id}`, {
      params: { path: { id: 'f-1' } },
    });
    expect((await screen.findByRole('status')).textContent).toBe('Feed deleted.');
    expect(document.activeElement).toBe(screen.getByLabelText(/Feed address/));
  });
});

describe('UnreadCard', () => {
  it('sums the unread items of every feed and links to the page', async () => {
    answer([feed({ unreadCount: 2 }), feed({ id: 'f-2', unreadCount: 3 })], []);
    render(<UnreadCard />);
    const link = await screen.findByRole('link', { name: '5 unread items in your feeds' });
    expect(link.getAttribute('href')).toBe('#feeds');
    expect(screen.getByRole('heading', { name: 'Needs your attention: feeds' })).toBeDefined();
  });

  it('says nothing is new, and offers a retry when the feeds fail to load', async () => {
    mocks.get.mockResolvedValueOnce(refused(500));
    render(<UnreadCard />);
    expect((await screen.findByRole('alert')).textContent).toBe('Your feeds could not be loaded.');
    answer([feed({ unreadCount: 0 })], []);
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Nothing new in your feeds.')).toBeDefined();
  });

  it('shows the French wording', async () => {
    await i18n.changeLanguage('fr');
    answer([feed({ unreadCount: 1 })], []);
    render(<UnreadCard />);
    expect(
      await screen.findByRole('link', { name: '1 article non lu dans votre veille' }),
    ).toBeDefined();
  });
});
