import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { load, loadOneOnOnes, write } from './one-on-ones-api';
import type { CareerProblem, Loaded, OneOnOneSummary } from './one-on-ones-api';

const LIST = '/api/modules/career/people/{personId}/objectives';
const ONE = '/api/modules/career/objectives/{id}';
const KEY_RESULTS = '/api/modules/career/objectives/{id}/key-results';
const KEY_RESULT = '/api/modules/career/objectives/{id}/key-results/{resultId}';
const LINK = '/api/modules/career/objectives/{id}/one-on-ones/{oneOnOneId}';

export type Objective =
  ApiPaths[typeof LIST]['get']['responses'][200]['content']['application/json'][number];
export type ObjectiveFields = Pick<Objective, 'title' | 'dueOn' | 'status' | 'progress'>;

export const OBJECTIVE_STATUSES = ['on_track', 'at_risk', 'done', 'carried_over'] as const;

/** A year's objectives and the person's 1:1s, to name the linked ones and offer the linkable. */
export interface ObjectivesView {
  objectives: Objective[];
  oneOnOnes: OneOnOneSummary[];
}

export async function loadObjectivesView(
  personId: string,
  year: number,
): Promise<Loaded<ObjectivesView>> {
  const [objectives, oneOnOnes] = await Promise.all([
    load(() => apiClient.GET(LIST, { params: { path: { personId }, query: { year } } })),
    loadOneOnOnes(personId),
  ]);
  if (objectives.kind === 'failed') return objectives;
  if (oneOnOnes.kind === 'failed') return oneOnOnes;
  return { kind: 'loaded', value: { objectives: objectives.value, oneOnOnes: oneOnOnes.value } };
}

export function createObjective(
  personId: string,
  year: number,
  body: ObjectiveFields,
): Promise<CareerProblem | null> {
  return write(() =>
    apiClient.POST(LIST, { params: { path: { personId } }, body: { year, ...body } }),
  );
}

export function updateObjective(
  id: string,
  body: Partial<ObjectiveFields>,
): Promise<CareerProblem | null> {
  return write(() => apiClient.PATCH(ONE, { params: { path: { id } }, body }));
}

export function addKeyResult(id: string, text: string): Promise<CareerProblem | null> {
  return write(() => apiClient.POST(KEY_RESULTS, { params: { path: { id } }, body: { text } }));
}

export function removeKeyResult(id: string, resultId: string): Promise<CareerProblem | null> {
  return write(() => apiClient.DELETE(KEY_RESULT, { params: { path: { id, resultId } } }));
}

export function linkOneOnOne(id: string, oneOnOneId: string): Promise<CareerProblem | null> {
  return write(() => apiClient.PUT(LINK, { params: { path: { id, oneOnOneId } } }));
}

export function unlinkOneOnOne(id: string, oneOnOneId: string): Promise<CareerProblem | null> {
  return write(() => apiClient.DELETE(LINK, { params: { path: { id, oneOnOneId } } }));
}
