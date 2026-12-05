import { useSyncExternalStore } from 'react';

/** The screens of the app, one per URL hash: each is its own page, not a section of one. */
export type Page = 'home' | 'people' | 'teams' | 'tasks' | 'plan-builder' | 'settings';

const PAGE_BY_HASH: Readonly<Record<string, Page>> = {
  '#people': 'people',
  '#teams': 'teams',
  '#tasks': 'tasks',
  '#plan-builder': 'plan-builder',
  '#settings': 'settings',
  // The key screen moved into settings; old links and saved return hashes still land there.
  '#encryption-key': 'settings',
};

/** Any hash that names no page (none, #home, #top) is the today view. */
export function pageOf(hash: string): Page {
  // A hash always starts with '#', so it can never name an Object.prototype key.
  return PAGE_BY_HASH[hash] ?? 'home';
}

function subscribe(onChange: () => void): () => void {
  window.addEventListener('hashchange', onChange);
  return () => window.removeEventListener('hashchange', onChange);
}

/** The page the URL hash names, re-rendered on every hash change (links, back, forward). */
export function useCurrentPage(): Page {
  return pageOf(useSyncExternalStore(subscribe, () => window.location.hash));
}
