import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { load } from './one-on-ones-api';
import type { Loaded } from './one-on-ones-api';
import { loadPath, loadPlacement } from './training-api';
import type { CareerPath, Placement } from './training-api';

const PROFILE = '/api/modules/career/people/{personId}/profile';

export type CareerProfile =
  ApiPaths[typeof PROFILE]['get']['responses'][200]['content']['application/json'];

/** What the career section of a profile shows, loaded together. */
export interface ProfileView {
  profile: CareerProfile;
  /** Null while the person is on no career path. */
  placement: Placement | null;
  /** The placement's path, with its levels. */
  path: CareerPath | null;
}

export async function loadProfileView(personId: string): Promise<Loaded<ProfileView>> {
  const [profile, placement] = await Promise.all([
    load(() => apiClient.GET(PROFILE, { params: { path: { personId } } })),
    loadPlacement(personId),
  ]);
  if (profile.kind === 'failed') return profile;
  if (placement.kind === 'failed' && placement.problem !== 'placement_not_found') return placement;
  const placed = placement.kind === 'loaded' ? placement.value : null;
  const path = placed === null ? null : await loadPath(placed.pathId);
  if (path?.kind === 'failed') return path;
  return {
    kind: 'loaded',
    value: { profile: profile.value, placement: placed, path: path?.value ?? null },
  };
}
