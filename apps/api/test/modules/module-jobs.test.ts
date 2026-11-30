import type { JobHandler, ModuleManifest, ModuleRight } from '@bosco/module-sdk';
import { describe, expect, it } from 'vitest';

import { assertBackgroundManifest } from '@/modules/module-jobs.js';

class Handler implements JobHandler {
  async handle(): Promise<void> {}
}

const manifest = (
  rights: readonly ModuleRight[],
  extra: Partial<ModuleManifest>,
): ModuleManifest => ({
  name: 'notes',
  version: '0.0.1',
  rights,
  controllers: [],
  migrationsFolder: '/nowhere',
  ...extra,
});

describe('assertBackgroundManifest', () => {
  it('accepts declared events and jobs with their rights', () => {
    expect(() =>
      assertBackgroundManifest(
        manifest(['events:subscribe', 'jobs'], {
          events: { 'person.handed-over': Handler },
          jobs: { 'archive-notes': Handler },
        }),
      ),
    ).not.toThrow();
    expect(() => assertBackgroundManifest(manifest([], {}))).not.toThrow();
  });

  it('refuses events without events:subscribe, and jobs without jobs', () => {
    expect(() =>
      assertBackgroundManifest(manifest(['jobs'], { events: { 'person.handed-over': Handler } })),
    ).toThrow(/"events:subscribe"/);
    expect(() =>
      assertBackgroundManifest(manifest(['events:subscribe'], { jobs: { sweep: Handler } })),
    ).toThrow(/"jobs"/);
  });

  it('refuses an unknown event and a job name that is not lowercase words', () => {
    const unknownEvent = { 'person.deleted': Handler } as ModuleManifest['events'];
    expect(() =>
      assertBackgroundManifest(manifest(['events:subscribe'], { events: unknownEvent })),
    ).toThrow(/unknown events: person.deleted/);
    const inherited = { constructor: Handler } as ModuleManifest['events'];
    expect(() =>
      assertBackgroundManifest(manifest(['events:subscribe'], { events: inherited })),
    ).toThrow(/unknown events: constructor/);
    expect(() =>
      assertBackgroundManifest(manifest(['jobs'], { jobs: { 'Bad Name': Handler } })),
    ).toThrow(/invalid job names: Bad Name/);
  });
});
