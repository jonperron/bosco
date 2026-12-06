import { useSyncExternalStore } from 'react';

/** The screens of the app, one per URL hash: each is its own page, not a section of one. */
export type Page =
  | 'home'
  | 'people'
  | 'person'
  | 'teams'
  | 'tasks'
  | 'surveys'
  | 'budget'
  | 'dora'
  | 'feeds'
  | 'plan-builder'
  | 'settings';

const PAGE_BY_HASH: Readonly<Record<string, Page>> = {
  '#people': 'people',
  '#teams': 'teams',
  '#tasks': 'tasks',
  '#surveys': 'surveys',
  '#budget': 'budget',
  '#dora': 'dora',
  '#feeds': 'feeds',
  '#plan-builder': 'plan-builder',
  '#settings': 'settings',
  // The key screen moved into settings; old links and saved return hashes still land there.
  '#encryption-key': 'settings',
};

// One person's page: #person-<uuid>. It stays a plain #word, so sign-in can come back to it.
const PERSON_HASH = /^#person-([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})$/i;

/** The link to one person's page. */
export function personPageHash(personId: string): string {
  return `#person-${personId}`;
}

/** The person a person page shows, or null for any other hash. */
export function personIdOf(hash: string): string | null {
  // Lowercase, as the API writes ids: a pasted link in capitals is the same person.
  return PERSON_HASH.exec(hash)?.[1]?.toLowerCase() ?? null;
}

/** Any hash that names no page (none, #home, #top) is the today view. */
export function pageOf(hash: string): Page {
  if (personIdOf(hash) !== null) return 'person';
  // A hash always starts with '#', so it can never name an Object.prototype key.
  return PAGE_BY_HASH[hash] ?? 'home';
}

function subscribe(onChange: () => void): () => void {
  window.addEventListener('hashchange', onChange);
  return () => window.removeEventListener('hashchange', onChange);
}

/** The URL hash, re-rendered on every hash change (links, back, forward). */
export function useCurrentHash(): string {
  return useSyncExternalStore(subscribe, () => window.location.hash);
}
