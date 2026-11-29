import { isManagedBy, wasManagerOf, type Database } from '@bosco/db';

export interface ArchivedOneOnOne {
  /** The manager who wants to read (core.person id). */
  readonly readerId: string;
  /** The manager who wrote the note. */
  readonly authorId: string;
  /** The person the note is about. */
  readonly personId: string;
}

/**
 * Who reads an archived 1:1 note (one written before the person changed manager). Its author,
 * always. With sharing on (ONE_ON_ONE_SHARING), also the person's current manager, for notes a
 * previous manager of the person wrote. No one else: not the N+2, not another manager.
 * Contract: authorId and personId come from the stored note, never from the request, and the
 * note was written by the person's manager at the time (so its author's attachment has ended
 * once the note is archived). The setting applies to every archived note, whenever written.
 */
export async function canReadArchivedOneOnOne(
  db: Database,
  sharing: boolean,
  note: ArchivedOneOnOne,
): Promise<boolean> {
  if (note.readerId === note.authorId) return true;
  if (!sharing) return false;
  if (!(await isManagedBy(db, note.personId, note.readerId))) return false;
  return wasManagerOf(db, note.personId, note.authorId);
}
