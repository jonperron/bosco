import type { ApiPaths } from '@bosco/api-client';

import { apiClient } from '../api';
import { problemFor, write, type Problem } from '../people/people-api';

const NOTES = '/api/modules/example-notes/people/{personId}/notes';

export type Note =
  ApiPaths[typeof NOTES]['get']['responses'][200]['content']['application/json'][number];

export type NoteList = { kind: 'loaded'; notes: Note[] } | { kind: 'failed'; problem: Problem };

export async function loadNotes(personId: string): Promise<NoteList> {
  try {
    const { data, response } = await apiClient.GET(NOTES, { params: { path: { personId } } });
    if (data !== undefined) return { kind: 'loaded', notes: data };
    return { kind: 'failed', problem: problemFor(response.status) };
  } catch {
    return { kind: 'failed', problem: 'failed' };
  }
}

export function addNote(personId: string, text: string): Promise<Problem | null> {
  return write(() => apiClient.POST(NOTES, { params: { path: { personId } }, body: { text } }));
}
