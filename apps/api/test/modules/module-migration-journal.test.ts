import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';

import { describe, expect, it } from 'vitest';

/** Every module directory that ships migrations (modules/<name>/migrations). */
const MODULES_ROOT = path.join(import.meta.dirname, '..', '..', '..', '..', 'modules');
const MODULES = readdirSync(MODULES_ROOT, { withFileTypes: true })
  .filter((entry) => entry.isDirectory())
  .map((entry) => ({
    name: entry.name,
    migrationsFolder: path.join(MODULES_ROOT, entry.name, 'migrations'),
  }));

// The module migrator applies only migrations whose `when` is later than the last one applied: an
// entry merged with an earlier `when` than its predecessor would be skipped on every install.

interface Journal {
  readonly entries: readonly {
    readonly idx: number;
    readonly when: number;
    readonly tag: string;
  }[];
}

describe.each(MODULES.map((module) => ({ module })))(
  '$module.name migration journal',
  ({ module }) => {
    const journal = JSON.parse(
      readFileSync(path.join(module.migrationsFolder, 'meta', '_journal.json'), 'utf8'),
    ) as Journal;

    it('numbers its entries in increasing order, each later than the one before', () => {
      // A module's journal may start above 0 (career starts at 1): only the order matters.
      journal.entries.forEach((entry, index) => {
        expect(entry.tag.startsWith(String(entry.idx).padStart(4, '0'))).toBe(true);
        const previous = journal.entries[index - 1];
        if (previous !== undefined) {
          expect(entry.idx).toBeGreaterThan(previous.idx);
          expect(entry.when).toBeGreaterThan(previous.when);
        }
      });
    });
  },
);
