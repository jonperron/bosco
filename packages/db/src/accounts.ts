import { and, eq, isNull, sql } from 'drizzle-orm';
import type { Database } from './client.js';
import { violatedConstraint } from './pg-errors.js';
import { lockPeopleWrites } from './people-lock.js';
import { account, managerAttachment, person } from './schema.js';

export type Account = typeof account.$inferSelect;

/** Claims of an ID token the caller has already verified (signature, issuer, domain, email). */
export interface OidcIdentity {
  readonly subject: string;
  readonly email: string;
  readonly displayName: string;
}

/** The email belongs to an account with another OIDC subject; accounts are never merged. */
export class AccountEmailConflictError extends Error {
  constructor() {
    super('This email already belongs to another account.');
    this.name = 'AccountEmailConflictError';
  }
}

/**
 * The person with this email is already linked to another account, for example one whose email
 * has since changed. Refused like an email conflict; the message tells the logs which case it is.
 */
export class AccountPersonLinkedError extends AccountEmailConflictError {
  constructor() {
    super();
    this.message = 'The person with this email is already linked to another account.';
    this.name = 'AccountPersonLinkedError';
  }
}

/**
 * Creates the account at first login, or updates the email and display name of the account with
 * this subject. An account not yet linked to a person is linked to the person with its email
 * (case-insensitive), created if missing, unless that person has a current manager: then the
 * account stays unlinked (no person, no access). The link then stays when the email changes.
 * Refuses, with AccountEmailConflictError, an email held by an account with another subject, and with its
 * subclass AccountPersonLinkedError a person already linked to another account.
 */
export async function upsertAccountFromOidc(
  db: Database,
  identity: OidcIdentity,
): Promise<Account> {
  const { subject, email, displayName } = identity;
  try {
    return await db.transaction(async (tx) => {
      const [row] = await tx
        .insert(account)
        .values({ oidcSubject: subject, email, displayName })
        // updated_at moves at every login: $onUpdate does not run on an upsert.
        .onConflictDoUpdate({
          target: account.oidcSubject,
          set: { email, displayName, updatedAt: sql`now()` },
        })
        .returning();
      if (!row) throw new Error('The account upsert returned no row.');
      if (row.personId !== null) return row;

      // A concurrent writer of people waits here, then the select reads its row.
      await lockPeopleWrites(tx);
      await tx.insert(person).values({ displayName, email }).onConflictDoNothing();
      const [match] = await tx
        .select({ id: person.id })
        .from(person)
        .where(sql`lower(${person.email}) = lower(${email})`);
      if (!match) throw new Error('No person matches the account email.');
      // A person a manager already keeps is not this account's to claim: a recycled or guessed
      // email must not hand over someone's record. The email stays taken, so the account has no
      // person and no access; it is tried again at the next sign-in.
      const [managed] = await tx
        .select({ id: managerAttachment.id })
        .from(managerAttachment)
        .where(and(eq(managerAttachment.personId, match.id), isNull(managerAttachment.endedAt)))
        .limit(1);
      if (managed) return row;
      const [linked] = await tx
        .update(account)
        .set({ personId: match.id })
        .where(eq(account.id, row.id))
        .returning();
      if (!linked) throw new Error('The account link returned no row.');
      return linked;
    });
  } catch (error) {
    // No cause: the driver error's detail quotes the email, which must not reach logs.
    const constraint = violatedConstraint(error);
    if (constraint === 'account_email_lower_unique') throw new AccountEmailConflictError();
    if (constraint === 'account_person_id_unique') throw new AccountPersonLinkedError();
    throw error;
  }
}
