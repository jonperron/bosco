import { asc, eq, or } from 'drizzle-orm';

import type { Database } from './client.js';
import { isManagedBy } from './access.js';
import { account, auditLog, managerAttachment, person, team, teamMembership } from './schema.js';

/** The core rows a GDPR export holds about one person (lot 8). No secret: no session, no key. */
export interface PersonCoreExport {
  readonly person: {
    readonly id: string;
    readonly displayName: string;
    readonly email: string;
    readonly createdAt: Date;
    readonly updatedAt: Date;
  };
  /** Their login account, if linked; never its OIDC subject or sessions. */
  readonly account: {
    readonly id: string;
    readonly email: string;
    readonly displayName: string;
    readonly createdAt: Date;
    readonly updatedAt: Date;
  } | null;
  /** Who managed them, and when. */
  readonly managerAttachments: {
    readonly managerId: string;
    readonly startedAt: Date;
    readonly endedAt: Date | null;
  }[];
  /** Their team memberships; the team name only for teams the exporting manager owns. */
  readonly teamMemberships: {
    readonly teamId: string;
    readonly teamName: string | null;
    readonly startedAt: Date;
    readonly endedAt: Date | null;
  }[];
  /** The teams they own: filled only when a manager exports themselves. */
  readonly ownedTeams: { readonly id: string; readonly name: string; readonly createdAt: Date }[];
  /** Audit entries about them; as actor too, only when a manager exports themselves. */
  readonly auditEntries: {
    readonly occurredAt: Date;
    readonly action: string;
    readonly actorPersonId: string | null;
    readonly subjectPersonId: string | null;
    readonly module: string | null;
    readonly purpose: string | null;
  }[];
}

/**
 * Reads the core rows about the person for the manager exporting them, in one snapshot: null
 * unless the manager is the person or currently manages them (whether or not the person exists).
 */
export async function readPersonCoreExport(
  db: Database,
  managerId: string,
  personId: string,
): Promise<PersonCoreExport | null> {
  return db.transaction(
    async (tx) => {
      const self = managerId === personId;
      if (!self && !(await isManagedBy(tx, personId, managerId))) return null;
      const [found] = await tx
        .select({
          id: person.id,
          displayName: person.displayName,
          email: person.email,
          createdAt: person.createdAt,
          updatedAt: person.updatedAt,
        })
        .from(person)
        .where(eq(person.id, personId));
      if (found === undefined) return null;
      const [linked] = await tx
        .select({
          id: account.id,
          email: account.email,
          displayName: account.displayName,
          createdAt: account.createdAt,
          updatedAt: account.updatedAt,
        })
        .from(account)
        .where(eq(account.personId, personId));
      const managerAttachments = await tx
        .select({
          managerId: managerAttachment.managerId,
          startedAt: managerAttachment.startedAt,
          endedAt: managerAttachment.endedAt,
        })
        .from(managerAttachment)
        .where(eq(managerAttachment.personId, personId))
        .orderBy(asc(managerAttachment.startedAt), asc(managerAttachment.id));
      const memberships = await tx
        .select({
          teamId: teamMembership.teamId,
          name: team.name,
          owner: team.managerPersonId,
          startedAt: teamMembership.startedAt,
          endedAt: teamMembership.endedAt,
        })
        .from(teamMembership)
        .innerJoin(team, eq(team.id, teamMembership.teamId))
        .where(eq(teamMembership.personId, personId))
        .orderBy(asc(teamMembership.startedAt), asc(teamMembership.id));
      const ownedTeams = self
        ? await tx
            .select({ id: team.id, name: team.name, createdAt: team.createdAt })
            .from(team)
            .where(eq(team.managerPersonId, personId))
            .orderBy(asc(team.createdAt), asc(team.id))
        : [];
      const auditEntries = await tx
        .select({
          occurredAt: auditLog.occurredAt,
          action: auditLog.action,
          actorPersonId: auditLog.actorPersonId,
          subjectPersonId: auditLog.subjectPersonId,
          module: auditLog.module,
          purpose: auditLog.purpose,
        })
        .from(auditLog)
        // Their own activity as a manager (whom they opened notes about) is theirs alone: the
        // N+2 has no access, so their manager's export holds only the entries about them.
        .where(
          self
            ? or(eq(auditLog.actorPersonId, personId), eq(auditLog.subjectPersonId, personId))
            : eq(auditLog.subjectPersonId, personId),
        )
        .orderBy(asc(auditLog.occurredAt), asc(auditLog.id));
      return {
        person: found,
        account: linked ?? null,
        managerAttachments,
        // Another manager's team name is theirs to read, not the exporter's.
        teamMemberships: memberships.map(({ teamId, name, owner, startedAt, endedAt }) => ({
          teamId,
          teamName: owner === managerId ? name : null,
          startedAt,
          endedAt,
        })),
        ownedTeams,
        auditEntries,
      };
    },
    { isolationLevel: 'repeatable read', accessMode: 'read only' },
  );
}
