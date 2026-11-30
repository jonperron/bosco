import { Inject, Injectable } from '@nestjs/common';
import { and, eq, isNull, sql } from 'drizzle-orm';

import {
  MODULE_DATABASE,
  type CoreEvents,
  type EventHandler,
  type ModuleDatabase,
} from '@bosco/module-sdk';

import { note } from './note.table.js';

/** A handover archives the previous manager's notes on the person: neither moved nor active. */
@Injectable()
export class ArchiveOnHandover implements EventHandler<'person.handed-over'> {
  constructor(@Inject(MODULE_DATABASE) private readonly db: ModuleDatabase) {}

  async handle(event: CoreEvents['person.handed-over']): Promise<void> {
    await this.db
      .update(note)
      .set({ archivedAt: sql`now()` })
      .where(
        and(
          eq(note.personId, event.personId),
          eq(note.authorManagerId, event.previousManagerId),
          isNull(note.archivedAt),
        ),
      );
  }
}
