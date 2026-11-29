import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor } from '../people/people-api';
import type { Problem } from '../people/people-api';

export type ManagerKeyStatus =
  ApiPaths['/api/manager-key']['get']['responses'][200]['content']['application/json'];

export type ManagerKeyState =
  { kind: 'loaded'; status: ManagerKeyStatus } | { kind: 'failed'; problem: Problem };

export async function loadManagerKey(): Promise<ManagerKeyState> {
  try {
    const { data, response } = await apiClient.GET('/api/manager-key');
    if (data !== undefined) return { kind: 'loaded', status: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    // The API is unreachable: a transport rejection, not an answer.
    return { kind: 'failed', problem: 'failed' };
  }
}

/** Creates my key; on success, the recovery private key the API returns this one time only. */
export async function createManagerKey(): Promise<
  { kind: 'created'; recoveryKey: string } | { kind: 'failed'; problem: Problem }
> {
  try {
    const { data, response } = await apiClient.POST('/api/manager-key');
    if (data !== undefined) return { kind: 'created', recoveryKey: data.recoveryKey };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}
