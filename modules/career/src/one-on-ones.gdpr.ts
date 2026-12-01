import {
  EncryptionNotConfiguredError,
  MODULE_DATABASE,
  NoManagerKeyError,
  NotDecryptableError,
  type CoreContract,
  type GdprErase,
  type GdprHooks,
  type ModuleDatabase,
} from '@bosco/module-sdk';
import { Inject, Injectable, NotFoundException } from '@nestjs/common';
import { asc, eq, or } from 'drizzle-orm';

import type { OneOnOneResponse } from './one-on-ones.dto.js';
import { readOneOnOne } from './one-on-ones.service.js';
import { oneOnOne } from './schema.js';

/** Left out of an export, without a trace: what the exporting manager cannot open. */
const unreadable = (error: unknown): boolean =>
  error instanceof NotDecryptableError ||
  error instanceof NoManagerKeyError ||
  error instanceof EncryptionNotConfiguredError ||
  // The core refused a field (readOneOnOne's answer when decrypt returns null).
  error instanceof NotFoundException;

/** The person's 1:1s the exporting manager can read, decrypted, oldest first. */
@Injectable()
export class OneOnOnesGdpr implements GdprHooks {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async export(personId: string, core: CoreContract): Promise<{ oneOnOnes: OneOnOneResponse[] }> {
    const rows = await this.db
      .select()
      .from(oneOnOne)
      .where(eq(oneOnOne.personId, personId))
      .orderBy(asc(oneOnOne.scheduledAt), asc(oneOnOne.id));
    const oneOnOnes: OneOnOneResponse[] = [];
    for (const row of rows) {
      const note = { personId, authorManagerId: row.managerId };
      if (!(await core.oneOnOne.canRead(note))) continue;
      try {
        // readOnly carries no meaning in an export: every 1:1 is shown as read-only.
        oneOnOnes.push(await readOneOnOne(this.db, core, row, false));
      } catch (error) {
        if (!unreadable(error)) throw error;
      }
    }
    return { oneOnOnes };
  }
}

/**
 * Erasure: the 1:1s about the person, and the ones they wrote as a manager (their key goes with
 * them); agenda and action items follow by cascade.
 * shortcut: an erased manager's 1:1s are deleted, not re-encrypted for the person's current
 * manager as the plan's "Suppression d'un manager" decision asks; a follow-up PR to #88 does it.
 */
export const eraseOneOnOnes: GdprErase = async (personId, db) => {
  await db
    .delete(oneOnOne)
    .where(or(eq(oneOnOne.personId, personId), eq(oneOnOne.managerId, personId)));
};
