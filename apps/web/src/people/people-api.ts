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
