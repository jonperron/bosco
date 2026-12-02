import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { loadTeams } from '../teams/teams-api';
import type { Team } from '../teams/teams-api';
import { load, write } from './one-on-ones-api';
import type { CareerProblem, Loaded } from './one-on-ones-api';

const ITEMS = '/api/modules/career/people/{personId}/training-items';
const ITEM = '/api/modules/career/people/{personId}/training-items/{id}';
const BUDGET = '/api/modules/career/teams/{teamId}/budgets/{year}';
const PLACEMENT = '/api/modules/career/people/{personId}/placement';
const SKILLS = '/api/modules/career/people/{personId}/skills';
const SKILL = '/api/modules/career/people/{personId}/skills/{competencyId}';
const PATHS = '/api/modules/career/career-paths';
const PATH = '/api/modules/career/career-paths/{pathId}';

type Json<
  P extends keyof ApiPaths,
  M extends keyof ApiPaths[P],
  S extends number = 200,
> = ApiPaths[P][M] extends { responses: Record<S, { content: { 'application/json': infer T } }> }
  ? T
  : never;

export type TrainingItem = Json<typeof ITEM, 'put'>;
export type TrainingItemFields = Omit<TrainingItem, 'id' | 'budgetTeamId'> & {
  /** Omitted: the API keeps the stored team, else defaults to the person's team. */
  budgetTeamId?: string;
};
export type TeamBudget = Json<typeof BUDGET, 'get'>;
export type Placement = Json<typeof PLACEMENT, 'get'>;
export type PlacementFields = Placement;
export type Skill = Json<typeof SKILL, 'put'>;
export type PathSummary = Json<typeof PATHS, 'get'>[number];
export type CareerPath = Json<typeof PATH, 'get'>;

export const TRAINING_TYPES = ['course', 'conference', 'mentoring', 'on_the_job'] as const;
export const TRAINING_STATUSES = ['planned', 'in_progress', 'done'] as const;

export function loadTrainingItems(personId: string): Promise<Loaded<TrainingItem[]>> {
  return load(() => apiClient.GET(ITEMS, { params: { path: { personId } } }));
}

export function createTrainingItem(
  personId: string,
  body: TrainingItemFields,
): Promise<CareerProblem | null> {
  return write(() => apiClient.POST(ITEMS, { params: { path: { personId } }, body }));
}

export function updateTrainingItem(
  personId: string,
  id: string,
  body: TrainingItemFields,
): Promise<CareerProblem | null> {
  return write(() => apiClient.PUT(ITEM, { params: { path: { personId, id } }, body }));
}

export function removeTrainingItem(personId: string, id: string): Promise<CareerProblem | null> {
  return write(() => apiClient.DELETE(ITEM, { params: { path: { personId, id } } }));
}

export function loadTeamBudget(teamId: string, year: number): Promise<Loaded<TeamBudget>> {
  return load(() => apiClient.GET(BUDGET, { params: { path: { teamId, year } } }));
}

export function setTeamBudget(
  teamId: string,
  year: number,
  allocatedCents: number,
): Promise<Loaded<TeamBudget>> {
  return load(() =>
    apiClient.PUT(BUDGET, { params: { path: { teamId, year } }, body: { allocatedCents } }),
  );
}

export function loadPlacement(personId: string): Promise<Loaded<Placement>> {
  return load(() => apiClient.GET(PLACEMENT, { params: { path: { personId } } }));
}

export function savePlacement(
  personId: string,
  body: PlacementFields,
): Promise<CareerProblem | null> {
  return write(() => apiClient.PUT(PLACEMENT, { params: { path: { personId } }, body }));
}

export function loadSkills(personId: string): Promise<Loaded<Skill[]>> {
  return load(() => apiClient.GET(SKILLS, { params: { path: { personId } } }));
}

export function saveSkill(
  personId: string,
  competencyId: string,
  body: Omit<Skill, 'competencyId'>,
): Promise<CareerProblem | null> {
  return write(() => apiClient.PUT(SKILL, { params: { path: { personId, competencyId } }, body }));
}

export function removeSkill(personId: string, competencyId: string): Promise<CareerProblem | null> {
  return write(() => apiClient.DELETE(SKILL, { params: { path: { personId, competencyId } } }));
}

export function loadPaths(): Promise<Loaded<PathSummary[]>> {
  return load(() => apiClient.GET(PATHS));
}

export function loadPath(pathId: string): Promise<Loaded<CareerPath>> {
  return load(() => apiClient.GET(PATH, { params: { path: { pathId } } }));
}

/** Everything the training plan tab shows, loaded together. */
export interface TrainingView {
  items: TrainingItem[];
  skills: Skill[];
  /** Null while the person is on no career path. */
  placement: Placement | null;
  /** The placement's path, with its levels and competencies. */
  path: CareerPath | null;
  paths: PathSummary[];
  teams: Team[];
  year: number;
  /** This year's pools: of my teams, and of the teams this person's items are charged to. */
  budgets: Record<string, Loaded<TeamBudget>>;
}

export async function loadTrainingView(personId: string): Promise<Loaded<TrainingView>> {
  const year = new Date().getFullYear();
  const [items, skills, placement, paths, teams] = await Promise.all([
    loadTrainingItems(personId),
    loadSkills(personId),
    loadPlacement(personId),
    loadPaths(),
    loadTeams(),
  ]);
  if (items.kind === 'failed') return items;
  if (skills.kind === 'failed') return skills;
  if (paths.kind === 'failed') return paths;
  if (teams.kind === 'failed') return { kind: 'failed', problem: teams.problem };
  const notPlaced = placement.kind === 'failed' && placement.problem === 'placement_not_found';
  if (placement.kind === 'failed' && !notPlaced) return placement;
  const placed = placement.kind === 'loaded' ? placement.value : null;
  const path = placed === null ? null : await loadPath(placed.pathId);
  if (path?.kind === 'failed') return path;
  const teamIds = new Set(teams.teams.map((team) => team.id));
  for (const item of items.value) {
    if (item.year === year && item.budgetTeamId !== null) teamIds.add(item.budgetTeamId);
  }
  const budgets = Object.fromEntries(
    await Promise.all(
      [...teamIds].map(async (teamId) => [teamId, await loadTeamBudget(teamId, year)] as const),
    ),
  );
  return {
    kind: 'loaded',
    value: {
      items: items.value,
      skills: skills.value,
      placement: placed,
      path: path?.value ?? null,
      paths: paths.value,
      teams: teams.teams,
      year,
      budgets,
    },
  };
}
