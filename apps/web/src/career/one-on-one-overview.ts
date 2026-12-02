import { loadPeople } from '../people/people-api';
import type { Person } from '../people/people-api';
import { loadOneOnOnes } from './one-on-ones-api';
import type { OneOnOneSummary } from './one-on-ones-api';

/** After this many weeks without a 1:1, a person shows in "Needs your attention". */
export const ATTENTION_WEEKS = 4;
const WEEK_MS = 7 * 24 * 60 * 60 * 1000;

export interface PersonOneOnOnes {
  person: Person;
  oneOnOnes: OneOnOneSummary[];
}

export interface OneOnOneEntry {
  person: Person;
  scheduledAt: string;
}

/** A person with no 1:1 for `weeks` weeks, or never (`weeks` null). */
export interface AttentionItem {
  person: Person;
  weeks: number | null;
}

export interface OneOnOneOverview {
  /** 1:1s still to come, soonest first. */
  upcoming: OneOnOneEntry[];
  /** Each person's latest past 1:1, oldest first: who has waited longest comes first. */
  latest: OneOnOneEntry[];
  /** Longest wait first, people never met at the very top. */
  attention: AttentionItem[];
}

const byDate = (left: OneOnOneEntry, right: OneOnOneEntry) =>
  Date.parse(left.scheduledAt) - Date.parse(right.scheduledAt);

/** Sorts the manager's own 1:1s (not read-only ones: another manager's) into the today cards. */
export function summariseOneOnOnes(rows: PersonOneOnOnes[], now: Date): OneOnOneOverview {
  const upcoming: OneOnOneEntry[] = [];
  const latest: OneOnOneEntry[] = [];
  const attention: AttentionItem[] = [];
  for (const { person, oneOnOnes } of rows) {
    const mine = oneOnOnes.filter((oneOnOne) => !oneOnOne.readOnly);
    const future = mine.filter((oneOnOne) => Date.parse(oneOnOne.scheduledAt) > now.getTime());
    const past = mine.filter((oneOnOne) => Date.parse(oneOnOne.scheduledAt) <= now.getTime());
    upcoming.push(...future.map(({ scheduledAt }) => ({ person, scheduledAt })));
    const last = past.reduce<OneOnOneSummary | undefined>(
      (found, oneOnOne) =>
        found === undefined || Date.parse(oneOnOne.scheduledAt) > Date.parse(found.scheduledAt)
          ? oneOnOne
          : found,
      undefined,
    );
    if (last !== undefined) latest.push({ person, scheduledAt: last.scheduledAt });
    if (future.length > 0) continue;
    if (last === undefined) {
      attention.push({ person, weeks: null });
      continue;
    }
    const weeks = Math.floor((now.getTime() - Date.parse(last.scheduledAt)) / WEEK_MS);
    if (weeks >= ATTENTION_WEEKS) attention.push({ person, weeks });
  }
  return {
    upcoming: upcoming.sort(byDate),
    latest: latest.sort(byDate),
    attention: attention.sort(
      (left, right) =>
        (right.weeks ?? Number.MAX_SAFE_INTEGER) - (left.weeks ?? Number.MAX_SAFE_INTEGER),
    ),
  };
}

export type OverviewLoad = { kind: 'loaded'; overview: OneOnOneOverview } | { kind: 'failed' };

/**
 * The people I manage and their 1:1s, through the existing routes.
 * shortcut: one 1:1 request per person (no summary route); add one to the career module if a
 * manager's people count makes the home page slow.
 */
export async function loadOneOnOneOverview(now: Date): Promise<OverviewLoad> {
  const people = await loadPeople();
  if (people.kind === 'failed') return { kind: 'failed' };
  const lists = await Promise.all(people.people.map((person) => loadOneOnOnes(person.id)));
  const rows: PersonOneOnOnes[] = [];
  for (const [index, list] of lists.entries()) {
    const person = people.people[index];
    if (list.kind === 'failed' || person === undefined) return { kind: 'failed' };
    rows.push({ person, oneOnOnes: list.value });
  }
  return { kind: 'loaded', overview: summariseOneOnOnes(rows, now) };
}
