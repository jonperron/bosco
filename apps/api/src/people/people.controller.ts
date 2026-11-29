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
  UnsupportedMediaTypeException,
  UseFilters,
} from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiBody,
  ApiConflictResponse,
  ApiConsumes,
  ApiCreatedResponse,
  ApiNoContentResponse,
  ApiNotFoundResponse,
  ApiOkResponse,
  ApiParam,
  ApiPayloadTooLargeResponse,
  ApiServiceUnavailableResponse,
  ApiTooManyRequestsResponse,
  ApiUnprocessableEntityResponse,
  ApiUnsupportedMediaTypeResponse,
} from '@nestjs/swagger';

import { PeopleWritesBusyFilter } from '../database/people-writes-busy.filter.js';
import { RETRY_AFTER_HEADER, TOO_MANY_WRITES } from '../auth/session.guard.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import { MAX_IMPORT_ROWS } from './people-csv.js';
import { PEOPLE_CSV_MAX_BYTES } from './people-csv-body.js';
import {
  CreatePersonBody,
  HandoverBody,
  PeopleImportResponse,
  PersonResponse,
  UpdatePersonBody,
} from './people.dto.js';
import { NOT_ELIGIBLE, NOT_MANAGED, PeopleService } from './people.service.js';

const EMAIL_TAKEN = { description: 'Another person already has this email.' };
// The OpenAPI generator runs without decorator metadata, so bodies and parameters are explicit.
const ID_PARAM = { name: 'id', type: String, format: 'uuid' };
const BUSY = {
  description: 'Another people write is in progress; retry after Retry-After seconds.',
  headers: RETRY_AFTER_HEADER,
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

  @Post('import')
  @HttpCode(200)
  @ApiConsumes('text/csv')
  @ApiBody({
    schema: { type: 'string' },
    description:
      `UTF-8 CSV, at most ${PEOPLE_CSV_MAX_BYTES} bytes and ${MAX_IMPORT_ROWS} rows: a header ` +
      'naming exactly display_name and email (any order), then one person per row.',
  })
  @ApiOkResponse({ type: PeopleImportResponse, description: 'The whole file was imported.' })
  @ApiUnprocessableEntityResponse({
    description:
      'Nothing imported: code people_csv_invalid, with problems as { line, code }. A row ' +
      'naming a person you do not manage is not_managed.',
  })
  @ApiPayloadTooLargeResponse({ description: 'Above the size bound: code payload_too_large.' })
  @ApiUnsupportedMediaTypeResponse({
    description: 'Not a text/csv body: code unsupported_media_type.',
  })
  @ApiServiceUnavailableResponse({
    description:
      'Another people write holds the lock, or an import statement timed out; nothing imported.',
    headers: RETRY_AFTER_HEADER,
  })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  importCsv(@ManagerId() managerId: string, @Body() body: unknown): Promise<PeopleImportResponse> {
    if (typeof body !== 'string') {
      throw new UnsupportedMediaTypeException({ statusCode: 415, code: 'unsupported_media_type' });
    }
    return this.people.importCsv(managerId, body);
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
  @ApiUnprocessableEntityResponse({
    description:
      `${NOT_ELIGIBLE} Code new_manager_not_eligible: no signed-in manager has this email, ` +
      "or it is yours or the person's.",
  })
  @ApiConflictResponse({ description: 'The new manager reports to this person.' })
  @ApiServiceUnavailableResponse(BUSY)
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  handOver(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: HandoverBody,
  ): Promise<void> {
    return this.people.handOver(managerId, id, body.toManagerEmail);
  }
}
