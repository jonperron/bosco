import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor } from '../people/people-api';
import type { Problem } from '../people/people-api';

const BASE = '/api/modules/feeds';
type FeedsPath = ApiPaths['/api/modules/feeds/feeds'];
export type Feed = FeedsPath['get']['responses'][200]['content']['application/json'][number];
type ItemsPath = ApiPaths['/api/modules/feeds/items'];
export type Item = ItemsPath['get']['responses'][200]['content']['application/json'][number];
export type FeedChange =
  ApiPaths['/api/modules/feeds/feeds/{id}']['patch']['requestBody']['content']['application/json'];

/** Why a fetch failed: the API's fixed codes, each with its own words. */
export const FETCH_ERRORS = [
  'invalid_url',
  'forbidden_address',
  'insecure_redirect',
  'too_many_redirects',
  'too_large',
  'timeout',
  'http_status',
  'network',
  'not_a_feed',
] as const;
export type FetchError = (typeof FETCH_ERRORS)[number];

/** The coded answers that need their own words, on top of the shared problems. */
const CODES = [...FETCH_ERRORS, 'feed_exists', 'too_many_feeds', 'refresh_too_soon', 'feed_paused'];
export type FeedProblem =
  | Problem
  | 'tooMany'
  | FetchError
  | 'feed_exists'
  | 'too_many_feeds'
  | 'refresh_too_soon'
  | 'feed_paused';

export interface FeedFailure {
  problem: FeedProblem;
  /** The site's HTTP status of an `http_status` failure. */
  httpStatus?: number;
  /** From Retry-After on a 429: how long to wait. */
  retryAfterSeconds?: number;
}

export type Loaded<T> = { kind: 'loaded'; value: T } | { kind: 'failed'; failure: FeedFailure };

function isFeedProblem(code: unknown): code is FeedProblem {
  return typeof code === 'string' && CODES.includes(code);
}

/** Maps a refused answer; the contract declares no error body, so it is read as unknown. */
function failureOf(response: Response, error: unknown): FeedFailure {
  const seconds = Number(response.headers.get('Retry-After'));
  const wait = Number.isInteger(seconds) && seconds > 0 ? { retryAfterSeconds: seconds } : {};
  const body =
    typeof error === 'object' && error !== null ? (error as Record<string, unknown>) : {};
  if (isFeedProblem(body['code'])) {
    const status = body['status'];
    return {
      problem: body['code'],
      ...(typeof status === 'number' ? { httpStatus: status } : {}),
      ...wait,
    };
  }
  if (response.status === 429) return { problem: 'tooMany', ...wait };
  return { problem: problemFor(response.status) };
}

async function call<T>(
  send: () => Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<Loaded<T | undefined>> {
  try {
    const { data, error, response } = await send();
    if (response.ok) return { kind: 'loaded', value: data };
    return { kind: 'failed', failure: failureOf(response, error) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', failure: { problem: 'failed' } };
  }
}

/** A read: its answer must carry a body. */
async function read<T>(
  send: () => Promise<{ data?: T; error?: unknown; response: Response }>,
): Promise<Loaded<T>> {
  const loaded = await call(send);
  if (loaded.kind === 'failed') return loaded;
  return loaded.value === undefined
    ? { kind: 'failed', failure: { problem: 'failed' } }
    : { kind: 'loaded', value: loaded.value };
}

/** A write: null once done. */
async function write(
  send: () => Promise<{ data?: unknown; error?: unknown; response: Response }>,
): Promise<FeedFailure | null> {
  const outcome = await call(send);
  return outcome.kind === 'failed' ? outcome.failure : null;
}

const byId = (id: string) => ({ params: { path: { id } } });

export function loadFeeds(): Promise<Loaded<Feed[]>> {
  return read(() => apiClient.GET(`${BASE}/feeds`));
}

/** The unread items, newest first; of one feed, or of all of them. */
export function loadUnreadItems(feed: string | null): Promise<Loaded<Item[]>> {
  const query = feed === null ? { unread: true } : { feed, unread: true };
  return read(() => apiClient.GET(`${BASE}/items`, { params: { query } }));
}

/** Follows a feed: the API fetches it once, so a wrong address fails at once. */
export function addFeed(url: string): Promise<FeedFailure | null> {
  return write(() => apiClient.POST(`${BASE}/feeds`, { body: { url } }));
}

export function changeFeed(id: string, body: FeedChange): Promise<FeedFailure | null> {
  return write(() => apiClient.PATCH(`${BASE}/feeds/{id}`, { ...byId(id), body }));
}

export function deleteFeed(id: string): Promise<FeedFailure | null> {
  return write(() => apiClient.DELETE(`${BASE}/feeds/{id}`, byId(id)));
}

/** Queues a fetch now; at most once a minute per feed. */
export function refreshFeed(id: string): Promise<FeedFailure | null> {
  return write(() => apiClient.POST(`${BASE}/feeds/{id}/refresh`, byId(id)));
}

/** Marks some items read, or every unread item of one feed. */
export function markRead(
  target: { ids: string[] } | { feed: string },
): Promise<FeedFailure | null> {
  return write(() => apiClient.POST(`${BASE}/items/read`, { body: target }));
}
