import { eq, isNull, ne, notInArray, or, sql } from 'drizzle-orm';
import type { Database } from './client.js';
import {
  account,
  managerAttachment,
  organisation,
  person,
  team,
  teamMembership,
} from './schema.js';

// Fictitious on purpose: no real person, no real domain (example.com is reserved, RFC 2606).
const NAMES = [
  ['Alex', 'Alpha'],
  ['Camille', 'Delta'],
  ['Sacha', 'Sigma'],
  ['Morgan', 'Omega'],
  ['Charlie', 'Alpha'],
  ['Noa', 'Delta'],
  ['Eden', 'Sigma'],
  ['Lou', 'Omega'],
  ['Robin', 'Alpha'],
  ['Andrea', 'Delta'],
  ['Jules', 'Sigma'],
  ['Dominique', 'Omega'],
] as const;

const DEMO_ORGANISATION_NAME = 'Demo organisation';
// The OIDC subject of the local-mode account (crates/bosco-contract, local_manager_identity).
const LOCAL_SUBJECT = 'local';
const PREVIOUS_PERIOD_START = '2024-01-01T00:00:00Z';
const CURRENT_PERIOD_START = '2025-01-01T00:00:00Z';

// Fixed ids make the seed idempotent: a rerun conflicts on every primary key and inserts nothing.
const KIND = { person: 1, team: 2, membership: 3, attachment: 4 } as const;
function demoId(kind: keyof typeof KIND, index: number): string {
  const suffix = `${String(KIND[kind]).padStart(4, '0')}${String(index).padStart(8, '0')}`;
  return `00000000-0000-4000-8000-${suffix}`;
}

// Fresh Date objects on every call, so a caller mutating one cannot alter later results.
function period(startedAt: string, endedAt: string | null) {
  return { startedAt: new Date(startedAt), endedAt: endedAt === null ? null : new Date(endedAt) };
}

/**
 * The demo organisation: 12 people and 2 teams, all attached to the local-mode manager, with one
 * manager change and one team change.
 */
export function demoData() {
  // Seeded before the first local-mode start, the local account links to this person by email
  // (it has no manager); seeded after it, seedDemoData uses the account's own person instead.
  const manager = {
    id: demoId('person', 0),
    displayName: 'Local manager',
    email: 'manager@localhost',
  };
  const people = NAMES.map(([firstName, lastName], index) => ({
    id: demoId('person', index + 1),
    displayName: `${firstName} ${lastName}`,
    email: `${firstName}.${lastName}@example.com`.toLowerCase(),
  }));
  const personId = (index: number) => demoId('person', index);
  const teams = [
    { id: demoId('team', 1), name: 'Platform', managerPersonId: manager.id },
    { id: demoId('team', 2), name: 'Product', managerPersonId: manager.id },
  ];

  // [person, team or manager, start, end]
  type Period = readonly [number, number, string, string | null];
  const memberships: Period[] = [
    [2, 1, CURRENT_PERIOD_START, null],
    [4, 1, CURRENT_PERIOD_START, null],
    [5, 1, CURRENT_PERIOD_START, null],
    [6, 1, CURRENT_PERIOD_START, null],
    [7, 1, CURRENT_PERIOD_START, null],
    [3, 2, CURRENT_PERIOD_START, null],
    [8, 1, PREVIOUS_PERIOD_START, CURRENT_PERIOD_START],
    [8, 2, CURRENT_PERIOD_START, null],
    [9, 2, CURRENT_PERIOD_START, null],
    [10, 2, CURRENT_PERIOD_START, null],
    [11, 2, CURRENT_PERIOD_START, null],
    [12, 2, CURRENT_PERIOD_START, null],
  ];
  // Index 0 is the local manager; person 4 reported to person 3 before.
  const attachments: Period[] = [
    ...people.map((_member, index): Period => [index + 1, 0, CURRENT_PERIOD_START, null]),
    [4, 3, PREVIOUS_PERIOD_START, CURRENT_PERIOD_START],
  ];

  return {
    organisation: { name: DEMO_ORGANISATION_NAME },
    manager,
    people,
    teams,
    memberships: memberships.map(([member, teamIndex, startedAt, endedAt], index) => ({
      id: demoId('membership', index + 1),
      personId: personId(member),
      teamId: demoId('team', teamIndex),
      ...period(startedAt, endedAt),
    })),
    attachments: attachments.map(([member, manager, startedAt, endedAt], index) => ({
      id: demoId('attachment', index + 1),
      personId: personId(member),
      managerId: personId(manager),
      ...period(startedAt, endedAt),
    })),
  };
}

/**
 * Inserts the demo data; rows that already exist are left untouched, so reruns are no-ops.
 * Locks the core tables it checks, so a running server's writes cannot slip past the guard.
 * In local mode the server, which migrates the database, has already linked the local account
 * to a `manager@localhost` person of its own: that person becomes the demo manager, so the local
 * manager sees the demo. Refuses to run when the database already holds a real organisation,
 * people, teams or accounts (any account but the local one).
 */
export async function seedDemoData(db: Database): Promise<void> {
  const data = demoData();
  const demoPersonIds = [data.manager, ...data.people].map((member) => member.id);
  const demoTeamIds = data.teams.map((demoTeam) => demoTeam.id);
  await db.transaction(
    async (tx) => {
      // A local-mode server may be running. The lock comes before any read, so the serializable
      // snapshot is taken once concurrent writers are done; they wait for the seed in turn.
      await tx.execute(sql`set local lock_timeout = '5s'`);
      await tx.execute(
        sql`lock table core.organisation, core.person, core.team, core.team_membership,
          core.manager_attachment, core.account in share row exclusive mode`,
      );
      const otherOrganisations = await tx.$count(
        organisation,
        ne(organisation.name, DEMO_ORGANISATION_NAME),
      );
      // The person the local-mode start linked to the local account (the demo manager when the
      // seed ran first). Alone, it manages no one; any non-demo team refuses below.
      // shortcut: module rows (tasks, career paths) of a local manager who used the app without
      // people are not checked, so the demo joins them; check module tables if that matters.
      const [local] = await tx
        .select({ personId: account.personId })
        .from(account)
        .where(eq(account.oidcSubject, LOCAL_SUBJECT));
      const managerId = local?.personId ?? data.manager.id;
      const otherPeople = await tx.$count(
        person,
        notInArray(person.id, [...demoPersonIds, managerId]),
      );
      const otherTeams = await tx.$count(team, notInArray(team.id, demoTeamIds));
      // Any account but the local one is a real manager who signed in; an unlinked local account
      // means its person is managed by someone, so real people exist.
      const accounts = await tx.$count(
        account,
        or(ne(account.oidcSubject, LOCAL_SUBJECT), isNull(account.personId)),
      );
      if (otherOrganisations + otherPeople + otherTeams + accounts > 0) {
        throw new Error(
          'Refusing to seed: the database holds a non-demo organisation, people, teams or ' +
            'accounts. Seed an empty database, or one the API has only started on.',
        );
      }
      const asManager = (id: string) => (id === data.manager.id ? managerId : id);
      // Conflicts only on the fixed ids are expected; any other conflict must fail loudly.
      await tx
        .insert(organisation)
        .values(data.organisation)
        .onConflictDoNothing({ target: organisation.id });
      await tx
        .insert(person)
        .values(managerId === data.manager.id ? [data.manager, ...data.people] : data.people)
        .onConflictDoNothing({ target: person.id });
      await tx
        .insert(team)
        .values(
          data.teams.map((demoTeam) => ({
            ...demoTeam,
            managerPersonId: asManager(demoTeam.managerPersonId),
          })),
        )
        .onConflictDoNothing({ target: team.id });
      await tx
        .insert(teamMembership)
        .values(data.memberships)
        .onConflictDoNothing({ target: teamMembership.id });
      await tx
        .insert(managerAttachment)
        .values(
          data.attachments.map((attachment) => ({
            ...attachment,
            managerId: asManager(attachment.managerId),
          })),
        )
        .onConflictDoNothing({ target: managerAttachment.id });
    },
    { isolationLevel: 'serializable' },
  );
}
