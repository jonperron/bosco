import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { loadTeams } from '../teams/teams-api';
import { load, write } from './one-on-ones-api';
import type { CareerProblem, Loaded } from './one-on-ones-api';
import { loadPath, loadPaths, loadPlacement } from './training-api';
import type { CareerPath, PathSummary, Placement } from './training-api';

const GAP = '/api/modules/career/people/{personId}/plan-builder/gap';
const PLAN = '/api/modules/career/people/{personId}/plan-builder';
const ASSESSMENT = '/api/modules/career/people/{personId}/assessments/{competencyId}';

export type Gap = ApiPaths[typeof GAP]['get']['responses'][200]['content']['application/json'];
export type GapRow = Gap['rows'][number];
export type PlanBody = ApiPaths[typeof PLAN]['post']['requestBody']['content']['application/json'];
export type PlanResult =
  ApiPaths[typeof PLAN]['post']['responses'][201]['content']['application/json'];
/** What step 1 chose: kept in the builder, written as the placement only by the final save. */
export type PlanTarget = Pick<
  PlanBody,
  'pathId' | 'currentLevelId' | 'targetLevelId' | 'targetDate'
>;

/** The most skills one plan may pick (the API refuses more). */
export const MAX_PICKS = 4;
/** The most training items one plan may add (the API's PLAN_ITEMS_MAX). */
export const MAX_ITEMS = 20;

export function loadGap(personId: string, target: PlanTarget): Promise<Loaded<Gap>> {
  const { pathId, currentLevelId, targetLevelId } = target;
  const query = { pathId, currentLevelId, targetLevelId };
  return load(() => apiClient.GET(GAP, { params: { path: { personId }, query } }));
}

export function savePlan(personId: string, body: PlanBody): Promise<Loaded<PlanResult>> {
  return load(() => apiClient.POST(PLAN, { params: { path: { personId } }, body }));
}

/** Today in the browser's time zone, as the API's `date` (YYYY-MM-DD). */
function today(): string {
  const now = new Date();
  const pad = (part: number) => String(part).padStart(2, '0');
  return `${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}`;
}

/** One assessment per competency: this one replaces the last, dated today. */
export function saveAssessment(
  personId: string,
  competencyId: string,
  levels: { selfLevel: number; managerLevel: number },
): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.PUT(ASSESSMENT, {
      params: { path: { personId, competencyId } },
      body: { ...levels, assessedOn: today() },
    }),
  );
}

/** What step 1 starts from: the paths, and the person's placement (null: on no path yet). */
export interface PlanStart {
  paths: PathSummary[];
  placement: Placement | null;
  path: CareerPath | null;
  /** My teams: the pools a training item's cost can be charged to. */
  teams: { id: string; name: string }[];
}

export async function loadPlanStart(personId: string): Promise<Loaded<PlanStart>> {
  const [paths, placement, teams] = await Promise.all([
    loadPaths(),
    loadPlacement(personId),
    loadTeams(),
  ]);
  if (paths.kind === 'failed') return paths;
  if (teams.kind === 'failed') return { kind: 'failed', problem: teams.problem };
  const notPlaced = placement.kind === 'failed' && placement.problem === 'placement_not_found';
  if (placement.kind === 'failed' && !notPlaced) return placement;
  const placed = placement.kind === 'loaded' ? placement.value : null;
  const path = placed === null ? null : await loadPath(placed.pathId);
  if (path?.kind === 'failed') return path;
  return {
    kind: 'loaded',
    value: {
      paths: paths.value,
      placement: placed,
      path: path?.value ?? null,
      teams: teams.teams.map(({ id, name }) => ({ id, name })),
    },
  };
}
