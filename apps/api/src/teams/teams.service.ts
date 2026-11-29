import { ConflictException, Inject, Injectable, NotFoundException } from '@nestjs/common';

import {
  addTeamMember,
  createOwnedTeam,
  endTeamMembership,
  findOwnedTeam,
  listOwnedTeams,
  listVisibleMembers,
  renameOwnedTeam,
  TeamMemberRefusedError,
  type Database,
  type Team,
  type TeamMember,
} from '@bosco/db';

import { DATABASE } from '../database/database.module.js';
import { NOT_MANAGED } from '../people/people.service.js';
import type { TeamDetailResponse, TeamMemberResponse, TeamResponse } from './teams.dto.js';

/** Same answer for a team that does not exist and one the manager does not own. */
export const NO_TEAM = 'No such team among your teams.';
/** Same answer for a person who is not a member and a member the manager no longer manages. */
export const NOT_MEMBER = 'No such current member in this team among the people you manage.';

const toResponse = ({ id, name }: Team): TeamResponse => ({ id, name });

const toMember = ({ personId, displayName, startedAt }: TeamMember): TeamMemberResponse => ({
  personId,
  displayName,
  startedAt: startedAt.toISOString(),
});

/** The teams of the signed-in manager: only those they own. */
@Injectable()
export class TeamsService {
  constructor(@Inject(DATABASE) private readonly db: Database) {}

  async list(managerId: string): Promise<TeamResponse[]> {
    return (await listOwnedTeams(this.db, managerId)).map(toResponse);
  }

  async create(managerId: string, name: string): Promise<TeamResponse> {
    return toResponse(await createOwnedTeam(this.db, managerId, name));
  }

  async read(managerId: string, teamId: string): Promise<TeamDetailResponse> {
    const found = await findOwnedTeam(this.db, managerId, teamId);
    if (found === null) throw new NotFoundException(NO_TEAM);
    const members = await listVisibleMembers(this.db, managerId, teamId);
    return { ...toResponse(found), members: members.map(toMember) };
  }

  async rename(managerId: string, teamId: string, name: string): Promise<TeamResponse> {
    const renamed = await renameOwnedTeam(this.db, managerId, teamId, name);
    if (renamed === null) throw new NotFoundException(NO_TEAM);
    return toResponse(renamed);
  }

  async addMember(
    managerId: string,
    teamId: string,
    personId: string,
  ): Promise<TeamMemberResponse> {
    try {
      return toMember(await addTeamMember(this.db, { managerId, teamId, personId }));
    } catch (error) {
      if (!(error instanceof TeamMemberRefusedError)) throw error;
      if (error.reason === 'team_not_owned') throw new NotFoundException(NO_TEAM);
      if (error.reason === 'person_not_managed') throw new NotFoundException(NOT_MANAGED);
      throw new ConflictException('This person is already a member of this team.');
    }
  }

  async endMembership(managerId: string, teamId: string, personId: string): Promise<void> {
    // First, so a caller who does not own the team learns nothing about its members.
    if ((await findOwnedTeam(this.db, managerId, teamId)) === null) {
      throw new NotFoundException(NO_TEAM);
    }
    if (!(await endTeamMembership(this.db, { managerId, teamId, personId }))) {
      throw new NotFoundException(NOT_MEMBER);
    }
  }
}
