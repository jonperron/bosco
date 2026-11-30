import {
  Controller,
  Delete,
  HttpCode,
  Inject,
  Param,
  ParseUUIDPipe,
  Res,
  UseFilters,
} from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiConflictResponse,
  ApiNoContentResponse,
  ApiNotFoundResponse,
  ApiParam,
  ApiServiceUnavailableResponse,
  ApiTooManyRequestsResponse,
} from '@nestjs/swagger';
import type { Response } from 'express';

import { COOKIE_BASE } from '../auth/auth.controller.js';
import { RETRY_AFTER_HEADER, SESSION_COOKIE, TOO_MANY_WRITES } from '../auth/session.guard.js';
import { PeopleWritesBusyFilter } from '../database/people-writes-busy.filter.js';
import { NOT_MANAGED } from '../people/people.service.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import { ERASURE_INCOMPLETE, PersonEraseService, STILL_MANAGES } from './person-erase.service.js';

@Controller('people')
@ManagerRoute()
@UseFilters(PeopleWritesBusyFilter)
export class PersonEraseController {
  constructor(@Inject(PersonEraseService) private readonly erasures: PersonEraseService) {}

  @Delete(':id')
  @HttpCode(204)
  @ApiParam({ name: 'id', type: String, format: 'uuid' })
  @ApiBadRequestResponse({ description: 'Invalid id.' })
  @ApiNoContentResponse({
    description:
      'GDPR erasure of a person you manage now, or of yourself: every row about them, in the ' +
      'core and in every module, enabled or not, is deleted; the audit log keeps an erase ' +
      'entry. Erasing yourself ends all your sessions and signs you out.',
  })
  @ApiNotFoundResponse({ description: NOT_MANAGED })
  @ApiConflictResponse({ description: `${STILL_MANAGES} Code still_manages.` })
  @ApiServiceUnavailableResponse({
    description:
      `${ERASURE_INCOMPLETE} Code erasure_incomplete. Or another people write is in progress: ` +
      'code people_writes_busy, retry after Retry-After seconds.',
    headers: RETRY_AFTER_HEADER,
  })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  async erase(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Res({ passthrough: true }) response: Response,
  ): Promise<void> {
    await this.erasures.erase(managerId, id);
    // The account and its sessions are gone: drop the dead cookie too.
    if (id === managerId) response.clearCookie(SESSION_COOKIE, COOKIE_BASE);
  }
}
