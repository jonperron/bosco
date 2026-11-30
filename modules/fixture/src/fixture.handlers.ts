import { Injectable } from '@nestjs/common';

import type {
  CoreContract,
  CoreEvents,
  EventHandler,
  JobData,
  JobHandler,
} from '@bosco/module-sdk';

/** What a handler saw, with the people its contract reached; the tests read it. */
export interface FixtureRun {
  readonly kind: 'event' | 'job';
  readonly input: unknown;
  /** Ids of the people the bound manager manages, from the contract. */
  readonly listed: readonly string[];
  /** The contract's answer for the person the input names. */
  readonly found: string | null;
}

export const fixtureRuns: FixtureRun[] = [];

/** Fails the next N runs, to prove retries; the tests set it. */
export const fixtureFailures = { remaining: 0 };

async function record(
  kind: FixtureRun['kind'],
  input: unknown,
  personId: unknown,
  core: CoreContract,
): Promise<void> {
  if (fixtureFailures.remaining > 0) {
    fixtureFailures.remaining -= 1;
    throw new Error('fixture: planned failure');
  }
  const listed = (await core.people.list()).map((person) => person.id);
  const found = typeof personId === 'string' ? await core.people.find(personId) : null;
  fixtureRuns.push({ kind, input, listed, found: found?.id ?? null });
}

@Injectable()
export class HandedOverHandler implements EventHandler<'person.handed-over'> {
  handle(event: CoreEvents['person.handed-over'], core: CoreContract): Promise<void> {
    return record('event', event, event.personId, core);
  }
}

@Injectable()
export class RecordJob implements JobHandler {
  handle(data: JobData, core: CoreContract): Promise<void> {
    return record('job', data, data['personId'], core);
  }
}
