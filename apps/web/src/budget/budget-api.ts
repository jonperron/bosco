import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor, write } from '../people/people-api';
import type { Problem } from '../people/people-api';

type Read<P extends keyof ApiPaths> = ApiPaths[P] extends {
  get: { responses: { 200: { content: { 'application/json': infer T } } } };
}
  ? T
  : never;
type Write<P extends keyof ApiPaths> = ApiPaths[P] extends {
  post: { requestBody?: { content: { 'application/json': infer T } } };
}
  ? T
  : never;
export type Overview = Read<'/api/modules/budget/overview'>;
export type Position = Read<'/api/modules/budget/positions'>[number];
export type PositionFields = Write<'/api/modules/budget/positions'>;
export type Licence = Read<'/api/modules/budget/licences'>[number];
export type LicenceFields = Write<'/api/modules/budget/licences'>;
export type Expense = Read<'/api/modules/budget/expenses'>[number];
export type ExpenseFields = Write<'/api/modules/budget/expenses'>;

/** The budget lines, in the overview's order; training stays in career. */
export const LINES = ['headcount', 'licences', 'expenses'] as const;
export type Line = (typeof LINES)[number];

export type Loaded<T> = { kind: 'loaded'; value: T } | { kind: 'failed'; problem: Problem };

async function read<T>(call: () => Promise<{ data?: T; response: Response }>): Promise<Loaded<T>> {
  try {
    const { data, response } = await call();
    if (data !== undefined) return { kind: 'loaded', value: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

export function loadOverview(team: string, year: number): Promise<Loaded<Overview>> {
  return read(() =>
    apiClient.GET('/api/modules/budget/overview', { params: { query: { team, year } } }),
  );
}

export function setAllocation(
  teamId: string,
  year: number,
  line: Line,
  allocatedCents: number,
): Promise<Problem | null> {
  return write(() =>
    apiClient.PUT('/api/modules/budget/allocations', {
      body: { teamId, year, line, allocatedCents },
    }),
  );
}

/** The licences of all my teams renewing from `from` to `to`, both days included. */
export function loadRenewals(from: string, to: string): Promise<Loaded<Licence[]>> {
  return read(() =>
    apiClient.GET('/api/modules/budget/licences', {
      params: { query: { renewingFrom: from, renewingTo: to } },
    }),
  );
}

/** The rows of one kind for a team and year, and their writes. */
export interface RowsApi<Row, Fields> {
  list: (team: string, year: number) => Promise<Loaded<Row[]>>;
  create: (body: Fields) => Promise<Problem | null>;
  update: (id: string, body: Fields) => Promise<Problem | null>;
  remove: (id: string) => Promise<Problem | null>;
}

const byTeamYear = (team: string, year: number) => ({ params: { query: { team, year } } });
const byId = (id: string) => ({ params: { path: { id } } });

export const positionsApi: RowsApi<Position, PositionFields> = {
  list: (team, year) =>
    read(() => apiClient.GET('/api/modules/budget/positions', byTeamYear(team, year))),
  create: (body) => write(() => apiClient.POST('/api/modules/budget/positions', { body })),
  update: (id, body) =>
    write(() => apiClient.PATCH('/api/modules/budget/positions/{id}', { ...byId(id), body })),
  remove: (id) => write(() => apiClient.DELETE('/api/modules/budget/positions/{id}', byId(id))),
};

export const licencesApi: RowsApi<Licence, LicenceFields> = {
  list: (team, year) =>
    read(() => apiClient.GET('/api/modules/budget/licences', byTeamYear(team, year))),
  create: (body) => write(() => apiClient.POST('/api/modules/budget/licences', { body })),
  update: (id, body) =>
    write(() => apiClient.PATCH('/api/modules/budget/licences/{id}', { ...byId(id), body })),
  remove: (id) => write(() => apiClient.DELETE('/api/modules/budget/licences/{id}', byId(id))),
};

export const expensesApi: RowsApi<Expense, ExpenseFields> = {
  list: (team, year) =>
    read(() => apiClient.GET('/api/modules/budget/expenses', byTeamYear(team, year))),
  create: (body) => write(() => apiClient.POST('/api/modules/budget/expenses', { body })),
  update: (id, body) =>
    write(() => apiClient.PATCH('/api/modules/budget/expenses/{id}', { ...byId(id), body })),
  remove: (id) => write(() => apiClient.DELETE('/api/modules/budget/expenses/{id}', byId(id))),
};
