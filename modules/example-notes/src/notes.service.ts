import { randomUUID } from 'node:crypto';

import {
  ConflictException,
  Inject,
  Injectable,
  NotFoundException,
  NotImplementedException,
} from '@nestjs/common';
import { and, asc, eq } from 'drizzle-orm';

import {
  CORE_CONTRACT,
  EncryptionNotConfiguredError,
  MODULE_DATABASE,
  NoManagerKeyError,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';

import type { NoteResponse } from './note.dto.js';
import { note, purposeOf, type NoteRow } from './note.table.js';

export const NO_KEY = 'Create your encryption key before writing notes.';
export const NO_ENCRYPTION = 'Encryption is not configured on this install.';

/** The contract's encryption errors, as HTTP answers the manager can act on. */
async function keyed<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    if (error instanceof NoManagerKeyError) throw new ConflictException(NO_KEY);
    if (error instanceof EncryptionNotConfiguredError) {
      throw new NotImplementedException(NO_ENCRYPTION);
    }
    throw error;
  }
}

/** Reads the plaintext once, then zeroes the buffer the contract handed over. */
function textOf(plaintext: Uint8Array): string {
  try {
    return new TextDecoder().decode(plaintext);
  } finally {
    plaintext.fill(0);
  }
}

const view = (row: NoteRow, text: string, mine: boolean, archived: boolean): NoteResponse => ({
  id: row.id,
  text,
  createdAt: row.createdAt.toISOString(),
  archived,
  mine,
});

/**
 * 1:1 notes, encrypted for their author through the core. A note is active while its author
 * manages the person and wrote it in the current attachment, archived (read-only) otherwise.
 */
@Injectable()
export class NotesService {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  /**
   * The manager's own notes on the person, active or archived, even once they no longer manage
   * the person: the query names only their own rows, so it learns nothing about the person. Their
   * current manager also gets the archived notes of previous managers the core lets them read.
   */
  async list(personId: string): Promise<NoteResponse[]> {
    const me = this.core.managerId();
    const managedSince = (await this.core.people.find(personId))?.managedSince ?? null;
    const managed = managedSince !== null;
    const rows = await this.db
      .select()
      .from(note)
      .where(
        managed
          ? eq(note.personId, personId)
          : and(eq(note.personId, personId), eq(note.authorManagerId, me)),
      )
      .orderBy(asc(note.createdAt), asc(note.id));
    const notes: NoteResponse[] = [];
    for (const row of rows) {
      const mine = row.authorManagerId === me;
      const plaintext = await this.open(row, mine);
      if (plaintext === null) continue;
      // Derived from the core's attachment, not from archived_at (the event may never run, and a
      // return A to B to A would revive a first-tenure note): active only if the author manages
      // the person now and wrote the note during this attachment.
      const archived =
        !mine || managedSince === null || row.createdAt < managedSince || row.archivedAt !== null;
      notes.push(view(row, textOf(plaintext), mine, archived));
    }
    return notes;
  }

  /** A new note by the person's current manager; 404 for anyone else. */
  async add(personId: string, text: string): Promise<NoteResponse> {
    const id = randomUUID();
    const ciphertext = await keyed(() =>
      this.core.oneOnOne.encrypt({ personId, plaintext: text, purpose: purposeOf(id) }),
    );
    if (ciphertext === null) throw new NotFoundException();
    const [row] = await this.db
      .insert(note)
      .values({ id, personId, authorManagerId: this.core.managerId(), ciphertext })
      .returning();
    if (row === undefined) throw new Error('The note was not stored.');
    return view(row, text, true, false);
  }

  /** The core decides who reads which note; null when it refuses. */
  private async open(row: NoteRow, mine: boolean): Promise<Uint8Array | null> {
    const stored = {
      personId: row.personId,
      authorManagerId: row.authorManagerId,
      ciphertext: row.ciphertext,
      purpose: purposeOf(row.id),
    };
    try {
      return await keyed(() => this.core.oneOnOne.decrypt(stored));
    } catch (error) {
      // A previous manager without a key any more: their notes are unreadable, not the list.
      if (!mine && error instanceof ConflictException) return null;
      throw error;
    }
  }
}
