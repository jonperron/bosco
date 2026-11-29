import {
  Body,
  Controller,
  Delete,
  Get,
  HttpCode,
  Inject,
  Param,
  ParseUUIDPipe,
  Patch,
  Post,
  UseFilters,
} from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiBody,
  ApiConflictResponse,
  ApiCreatedResponse,
  ApiNoContentResponse,
  ApiNotFoundResponse,
  ApiOkResponse,
  ApiParam,
  ApiServiceUnavailableResponse,
  ApiTooManyRequestsResponse,
} from '@nestjs/swagger';

import { RETRY_AFTER_HEADER, TOO_MANY_WRITES } from '../auth/session.guard.js';
import { PeopleWritesBusyFilter } from '../database/people-writes-busy.filter.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import {
  AddTeamMemberBody,
  TeamDetailResponse,
  TeamMemberResponse,
  TeamNameBody,
  TeamResponse,
} from './teams.dto.js';
import { NO_TEAM, NOT_MEMBER, TeamsService } from './teams.service.js';

// The OpenAPI generator runs without decorator metadata, so bodies and parameters are explicit.
const ID_PARAM = { name: 'id', type: String, format: 'uuid' };
const PERSON_ID_PARAM = { name: 'personId', type: String, format: 'uuid' };
const INVALID = { description: 'Invalid id or body.' };

@Controller('teams')
@ManagerRoute()
// Adding a member answers 503 when its bounded wait on the person's attachment runs out.
@UseFilters(PeopleWritesBusyFilter)
export class TeamsController {
  constructor(@Inject(TeamsService) private readonly teams: TeamsService) {}

  @Get()
  @ApiOkResponse({ type: [TeamResponse], description: 'The teams you own, by name.' })
  list(@ManagerId() managerId: string): Promise<TeamResponse[]> {
    return this.teams.list(managerId);
  }

  @Post()
  @ApiBody({ type: TeamNameBody })
  @ApiCreatedResponse({ type: TeamResponse, description: 'Created, owned by you.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  create(@ManagerId() managerId: string, @Body() body: TeamNameBody): Promise<TeamResponse> {
    return this.teams.create(managerId, body.name);
  }

  @Get(':id')
  @ApiParam(ID_PARAM)
  @ApiBadRequestResponse({ description: 'Invalid id.' })
  @ApiOkResponse({ type: TeamDetailResponse })
  @ApiNotFoundResponse({ description: NO_TEAM })
  read(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
  ): Promise<TeamDetailResponse> {
    return this.teams.read(managerId, id);
  }

  @Patch(':id')
  @ApiParam(ID_PARAM)
  @ApiBody({ type: TeamNameBody })
  @ApiOkResponse({ type: TeamResponse })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse({ description: NO_TEAM })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  rename(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: TeamNameBody,
  ): Promise<TeamResponse> {
    return this.teams.rename(managerId, id, body.name);
  }

  @Post(':id/members')
  @ApiParam(ID_PARAM)
  @ApiBody({ type: AddTeamMemberBody })
  @ApiCreatedResponse({ type: TeamMemberResponse, description: 'The person is a member from now.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse({ description: 'Not your team, or not a person you manage now.' })
  @ApiConflictResponse({ description: 'The person is already a member of this team.' })
  @ApiServiceUnavailableResponse({
    description:
      'A handover, import or add of this person is in progress; retry after Retry-After.',
    headers: RETRY_AFTER_HEADER,
  })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  addMember(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: AddTeamMemberBody,
  ): Promise<TeamMemberResponse> {
    return this.teams.addMember(managerId, id, body.personId);
  }

  @Delete(':id/members/:personId')
  @HttpCode(204)
  @ApiParam(PERSON_ID_PARAM)
  @ApiParam(ID_PARAM)
  @ApiBadRequestResponse({ description: 'Invalid id.' })
  @ApiNoContentResponse({ description: 'The membership ended; it stays in the history.' })
  @ApiNotFoundResponse({ description: `${NO_TEAM} Or: ${NOT_MEMBER}` })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  endMembership(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Param('personId', ParseUUIDPipe) personId: string,
  ): Promise<void> {
    return this.teams.endMembership(managerId, id, personId);
  }
}
