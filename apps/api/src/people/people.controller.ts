import {
  Body,
  Controller,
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
  ApiUnprocessableEntityResponse,
} from '@nestjs/swagger';

import { PeopleWritesBusyFilter } from '../database/people-writes-busy.filter.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import { CreatePersonBody, HandoverBody, PersonResponse, UpdatePersonBody } from './people.dto.js';
import { NOT_MANAGED, PeopleService } from './people.service.js';

const EMAIL_TAKEN = { description: 'Another person already has this email.' };
// The OpenAPI generator runs without decorator metadata, so bodies and parameters are explicit.
const ID_PARAM = { name: 'id', type: String, format: 'uuid' };
const BUSY = {
  description: 'Another people write is in progress; retry after Retry-After seconds.',
};
const TOO_MANY_WRITES = {
  description: 'Too many writes from your account; retry after Retry-After seconds.',
};

@Controller('people')
@ManagerRoute()
@UseFilters(PeopleWritesBusyFilter)
export class PeopleController {
  constructor(@Inject(PeopleService) private readonly people: PeopleService) {}

  @Get()
  @ApiOkResponse({ type: [PersonResponse], description: 'The people you manage, by name.' })
  list(@ManagerId() managerId: string): Promise<PersonResponse[]> {
    return this.people.list(managerId);
  }

  @Post()
  @ApiBody({ type: CreatePersonBody })
  @ApiCreatedResponse({ type: PersonResponse, description: 'Created, managed by you.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiConflictResponse(EMAIL_TAKEN)
  @ApiServiceUnavailableResponse(BUSY)
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  create(@ManagerId() managerId: string, @Body() body: CreatePersonBody): Promise<PersonResponse> {
    return this.people.create(managerId, { displayName: body.displayName, email: body.email });
  }

  @Get(':id')
  @ApiParam(ID_PARAM)
  @ApiBadRequestResponse({ description: 'Invalid id.' })
  @ApiOkResponse({ type: PersonResponse })
  @ApiNotFoundResponse({ description: NOT_MANAGED })
  read(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
  ): Promise<PersonResponse> {
    return this.people.read(managerId, id);
  }

  @Patch(':id')
  @ApiParam(ID_PARAM)
  @ApiBody({ type: UpdatePersonBody })
  @ApiOkResponse({ type: PersonResponse })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse({ description: NOT_MANAGED })
  @ApiConflictResponse({
    description: 'Another person already has this email, or this person signs in with theirs.',
  })
  @ApiServiceUnavailableResponse(BUSY)
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  update(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: UpdatePersonBody,
  ): Promise<PersonResponse> {
    return this.people.update(managerId, id, {
      displayName: body.displayName,
      email: body.email,
    });
  }

  @Post(':id/handover')
  @HttpCode(204)
  @ApiParam(ID_PARAM)
  @ApiBody({ type: HandoverBody })
  @ApiBadRequestResponse({ description: 'Invalid id or body.' })
  @ApiNoContentResponse({
    description: 'The new manager now manages this person; you no longer do.',
  })
  @ApiNotFoundResponse({ description: NOT_MANAGED })
  @ApiUnprocessableEntityResponse({ description: 'The new manager is not a manager account.' })
  @ApiConflictResponse({ description: 'The new manager reports to this person.' })
  @ApiServiceUnavailableResponse(BUSY)
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  handOver(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: HandoverBody,
  ): Promise<void> {
    return this.people.handOver(managerId, id, body.toManagerId);
  }
}
