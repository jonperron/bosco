import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor } from '../people/people-api';

const LIST = '/api/modules/career/people/{personId}/one-on-ones';
const ONE = '/api/modules/career/one-on-ones/{id}';

export type OneOnOneSummary =
  ApiPaths[typeof LIST]['get']['responses'][200]['content']['application/json'][number];
export type OneOnOne = ApiPaths[typeof ONE]['get']['responses'][200]['content']['application/json'];
export type OneOnOneFields = Pick<OneOnOne, 'privateNotes' | 'sharedSummary'>;

/** The stable codes the career module answers, each translated by the web app. */
const CODES = [
  'person_not_managed',
  'one_on_one_not_found',
  'item_not_found',
  'one_on_one_read_only',
  'agenda_changed',
  'too_many_items',
  'no_manager_key',
  'encryption_not_configured',
] as const;
type Code = (typeof CODES)[number];

/** What went wrong: the module's code when it gave one, else the shared problem of the status. */
export type CareerProblem = Code | ReturnType<typeof problemFor> | 'tooMany';

interface Answer {
  error?: unknown;
  response: Response;
}

function codeOf(error: unknown): Code | null {
  if (typeof error !== 'object' || error === null || !('code' in error)) return null;
  const { code } = error;
  return CODES.find((known) => known === code) ?? null;
}

function problemOf({ error, response }: Answer): CareerProblem {
  if (response.status === 429) return 'tooMany';
  return codeOf(error) ?? problemFor(response.status);
}

export type Loaded<T> = { kind: 'loaded'; value: T } | { kind: 'failed'; problem: CareerProblem };

async function load<T>(call: () => Promise<Answer & { data?: T }>): Promise<Loaded<T>> {
  try {
    const answer = await call();
    if (answer.data !== undefined) return { kind: 'loaded', value: answer.data };
    return { kind: 'failed', problem: problemOf(answer) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

/** Runs one write and maps its answer: null when it succeeded. */
async function write(call: () => Promise<Answer>): Promise<CareerProblem | null> {
  try {
    const answer = await call();
    return answer.response.ok ? null : problemOf(answer);
  } catch {
    return 'failed';
  }
}

export function loadOneOnOnes(personId: string): Promise<Loaded<OneOnOneSummary[]>> {
  return load(() => apiClient.GET(LIST, { params: { path: { personId } } }));
}

/**
 * Whether the career module is enabled, asked through a person's 1:1s: a disabled module is not
 * mounted, so its route answers a 404 that carries no code. Any other failure keeps the tab,
 * whose own load then shows the problem.
 */
export async function careerEnabled(personId: string): Promise<boolean> {
  const loaded = await loadOneOnOnes(personId);
  return loaded.kind === 'loaded' || loaded.problem !== 'notFound';
}

export function loadOneOnOne(id: string): Promise<Loaded<OneOnOne>> {
  return load(() => apiClient.GET(ONE, { params: { path: { id } } }));
}

export function startOneOnOne(personId: string, scheduledAt: string): Promise<Loaded<OneOnOne>> {
  return load(() =>
    apiClient.POST(LIST, { params: { path: { personId } }, body: { scheduledAt } }),
  );
}

export function saveOneOnOne(id: string, body: OneOnOneFields): Promise<CareerProblem | null> {
  return write(() => apiClient.PATCH(ONE, { params: { path: { id } }, body }));
}

export function addAgendaItem(id: string, text: string): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.POST('/api/modules/career/one-on-ones/{id}/agenda', {
      params: { path: { id } },
      body: { text },
    }),
  );
}

export function reorderAgenda(id: string, itemIds: string[]): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.PUT('/api/modules/career/one-on-ones/{id}/agenda/order', {
      params: { path: { id } },
      body: { itemIds },
    }),
  );
}

export function removeAgendaItem(id: string, itemId: string): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.DELETE('/api/modules/career/one-on-ones/{id}/agenda/{itemId}', {
      params: { path: { id, itemId } },
    }),
  );
}

export function addActionItem(id: string, text: string): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.POST('/api/modules/career/one-on-ones/{id}/action-items', {
      params: { path: { id } },
      body: { text },
    }),
  );
}

export function setActionItemDone(
  id: string,
  itemId: string,
  done: boolean,
): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.PATCH('/api/modules/career/one-on-ones/{id}/action-items/{itemId}', {
      params: { path: { id, itemId } },
      body: { done },
    }),
  );
}
