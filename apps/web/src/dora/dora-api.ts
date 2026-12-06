import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { read, write } from '../people/people-api';
import type { Loaded, Problem } from '../people/people-api';

type Read<P extends keyof ApiPaths> = ApiPaths[P] extends {
  get: { responses: { 200: { content: { 'application/json': infer T } } } };
}
  ? T
  : never;
export type Overview = Read<'/api/modules/dora/overview'>;
export type Deployments = Read<'/api/modules/dora/deployments'>;
export type Deployment = Deployments['deployments'][number];
export type Incidents = Read<'/api/modules/dora/incidents'>;
export type Incident = Incidents['incidents'][number];
export type Token = Read<'/api/modules/dora/tokens'>[number];
export type CreatedToken =
  ApiPaths['/api/modules/dora/tokens']['post']['responses'][201]['content']['application/json'];

/** The five metrics, in the page's order. */
export const METRICS = [
  'deploymentFrequency',
  'leadTime',
  'changeFailureRate',
  'reworkRate',
  'timeToRestore',
] as const;
export type Metric = (typeof METRICS)[number];

/** A team and a period, both days included (YYYY-MM-DD, UTC). */
export interface Period {
  team: string;
  from: string;
  to: string;
}

const query = (period: Period) => ({ params: { query: period } });

export function loadOverview(period: Period): Promise<Loaded<Overview>> {
  return read(() => apiClient.GET('/api/modules/dora/overview', query(period)));
}

export function loadDeployments(period: Period): Promise<Loaded<Deployments>> {
  return read(() => apiClient.GET('/api/modules/dora/deployments', query(period)));
}

export function loadIncidents(period: Period): Promise<Loaded<Incidents>> {
  return read(() => apiClient.GET('/api/modules/dora/incidents', query(period)));
}

export function loadTokens(team: string): Promise<Loaded<Token[]>> {
  return read(() => apiClient.GET('/api/modules/dora/tokens', { params: { query: { team } } }));
}

/** Creates an ingest token; its secret is in this answer only. */
export function createToken(teamId: string, label: string): Promise<Loaded<CreatedToken>> {
  return read(() => apiClient.POST('/api/modules/dora/tokens', { body: { teamId, label } }));
}

export function revokeToken(id: string): Promise<Problem | null> {
  return write(() =>
    apiClient.DELETE('/api/modules/dora/tokens/{id}', { params: { path: { id } } }),
  );
}
