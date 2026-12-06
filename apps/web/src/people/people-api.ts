import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';

export type Person =
  ApiPaths['/api/people']['get']['responses'][200]['content']['application/json'][number];
export type PersonFields = Pick<Person, 'displayName' | 'email'>;

/** What went wrong, from the status the API answered; the message depends on the action. */
export type Problem =
  | 'invalid'
  | 'signedOut'
  | 'notLinked'
  | 'notFound'
  | 'conflict'
  | 'notEligible'
  | 'busy'
  | 'failed';

const PROBLEM_BY_STATUS: Readonly<Record<number, Problem>> = {
  400: 'invalid',
  401: 'signedOut',
  403: 'notLinked',
  404: 'notFound',
  409: 'conflict',
  422: 'notEligible',
  503: 'busy',
};

export function problemFor(status: number): Problem {
  return PROBLEM_BY_STATUS[status] ?? 'failed';
}

export type PeopleList =
  { kind: 'loaded'; people: Person[] } | { kind: 'failed'; problem: Problem };

export async function loadPeople(): Promise<PeopleList> {
  try {
    const { data, response } = await apiClient.GET('/api/people');
    if (data !== undefined) return { kind: 'loaded', people: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

export type Loaded<T> = { kind: 'loaded'; value: T } | { kind: 'failed'; problem: Problem };

/** Runs one read and maps its answer. */
export async function read<T>(
  call: () => Promise<{ data?: T; response: Response }>,
): Promise<Loaded<T>> {
  try {
    const { data, response } = await call();
    if (data !== undefined) return { kind: 'loaded', value: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

/** Runs one write and maps its answer: null when it succeeded. */
export async function write(call: () => Promise<{ response: Response }>): Promise<Problem | null> {
  try {
    const { response } = await call();
    return response.ok ? null : problemFor(response.status);
  } catch {
    return 'failed';
  }
}

export function createPerson(body: PersonFields): Promise<Problem | null> {
  return write(() => apiClient.POST('/api/people', { body }));
}

export function updatePerson(id: string, body: Partial<PersonFields>): Promise<Problem | null> {
  return write(() => apiClient.PATCH('/api/people/{id}', { params: { path: { id } }, body }));
}

export function handOverPerson(id: string, toManagerEmail: string): Promise<Problem | null> {
  return write(() =>
    apiClient.POST('/api/people/{id}/handover', {
      params: { path: { id } },
      body: { toManagerEmail },
    }),
  );
}

export type PersonExport = { kind: 'file'; file: Blob } | { kind: 'failed'; problem: Problem };

/** The GDPR export of a person I manage, as the JSON file the API sends. */
export async function exportPerson(id: string): Promise<PersonExport> {
  try {
    const { data, response } = await apiClient.GET('/api/people/{id}/export', {
      params: { path: { id } },
      parseAs: 'blob',
    });
    if (data !== undefined) return { kind: 'file', file: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}

/** The erase answers that need their own wording, on top of the shared problems. */
export type EraseProblem = Problem | 'tooMany' | 'erasureIncomplete';
export interface EraseFailure {
  problem: EraseProblem;
  /** From Retry-After on a 429: how long the write limit still holds. */
  retryAfterSeconds?: number;
}

function retryAfter(response: Response): Pick<EraseFailure, 'retryAfterSeconds'> {
  const seconds = Number(response.headers.get('Retry-After'));
  return Number.isInteger(seconds) && seconds > 0 ? { retryAfterSeconds: seconds } : {};
}

/** GDPR erasure of a person I manage, or of myself (my own person id): null once done. */
export async function erasePerson(id: string): Promise<EraseFailure | null> {
  try {
    const { error, response } = await apiClient.DELETE('/api/people/{id}', {
      params: { path: { id } },
    });
    if (response.ok) return null;
    if (response.status === 429) return { problem: 'tooMany', ...retryAfter(response) };
    // 503 is also a busy people lock: only this code means a module failed to erase.
    // The contract declares no error body: read it as the unknown it is.
    const body: unknown = error;
    const incomplete =
      typeof body === 'object' &&
      body !== null &&
      'code' in body &&
      body.code === 'erasure_incomplete';
    return { problem: incomplete ? 'erasureIncomplete' : problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { problem: 'failed' };
  }
}
