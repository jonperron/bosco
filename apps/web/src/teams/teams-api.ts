import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { loadPeople, problemFor, write } from '../people/people-api';
import type { Person, Problem } from '../people/people-api';

export type Team =
  ApiPaths['/api/teams']['get']['responses'][200]['content']['application/json'][number];
export type TeamDetail =
  ApiPaths['/api/teams/{id}']['get']['responses'][200]['content']['application/json'];

export type TeamList = { kind: 'loaded'; teams: Team[] } | { kind: 'failed'; problem: Problem };

export async function loadTeams(): Promise<TeamList> {
  try {
    const { data, response } = await apiClient.GET('/api/teams');
    if (data !== undefined) return { kind: 'loaded', teams: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

/** One team with its members, and the people I manage, to pick new members from. */
export type TeamView =
  { kind: 'loaded'; team: TeamDetail; people: Person[] } | { kind: 'failed'; problem: Problem };

export async function loadTeamView(id: string): Promise<TeamView> {
  const [team, people] = await Promise.all([loadTeam(id), loadPeople()]);
  if (team.kind === 'failed') return team;
  if (people.kind === 'failed') return people;
  return { kind: 'loaded', team: team.team, people: people.people };
}

export async function loadTeam(
  id: string,
): Promise<{ kind: 'loaded'; team: TeamDetail } | { kind: 'failed'; problem: Problem }> {
  try {
    const { data, response } = await apiClient.GET('/api/teams/{id}', {
      params: { path: { id } },
    });
    if (data !== undefined) return { kind: 'loaded', team: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}

export function createTeam(name: string): Promise<Problem | null> {
  return write(() => apiClient.POST('/api/teams', { body: { name } }));
}

export function renameTeam(id: string, name: string): Promise<Problem | null> {
  return write(() =>
    apiClient.PATCH('/api/teams/{id}', { params: { path: { id } }, body: { name } }),
  );
}

export function addMember(id: string, personId: string): Promise<Problem | null> {
  return write(() =>
    apiClient.POST('/api/teams/{id}/members', { params: { path: { id } }, body: { personId } }),
  );
}

export function removeMember(id: string, personId: string): Promise<Problem | null> {
  return write(() =>
    apiClient.DELETE('/api/teams/{id}/members/{personId}', {
      params: { path: { id, personId } },
    }),
  );
}
