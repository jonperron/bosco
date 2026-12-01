import { apiClient } from './api';

/** The modules this install runs; empty when the API cannot tell. */
export async function loadEnabledModules(): Promise<string[]> {
  try {
    const { data } = await apiClient.GET('/api/modules');
    return data?.enabled ?? [];
  } catch {
    // Unreachable API: no module screens, the people list reports the outage.
    return [];
  }
}
