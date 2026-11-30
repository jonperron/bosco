import { Controller, Get, Header, Inject, Post, UseFilters } from '@nestjs/common';
import {
  ApiConflictResponse,
  ApiCreatedResponse,
  ApiOkResponse,
  ApiNotImplementedResponse,
  ApiServiceUnavailableResponse,
  ApiTooManyRequestsResponse,
} from '@nestjs/swagger';

import { RETRY_AFTER_HEADER, TOO_MANY_WRITES } from '../auth/session.guard.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import { CreatedManagerKeyResponse, ManagerKeyStatusResponse } from './manager-keys.dto.js';
import { KEY_EXISTS, ManagerKeysService, NO_MASTER_KEY } from './manager-keys.service.js';
import { MasterKeyStateFilter } from './master-key-state.filter.js';

/** The signed-in manager's own encryption key: whether it exists, and its one-time creation. */
@Controller('manager-key')
@ManagerRoute()
@UseFilters(MasterKeyStateFilter)
export class ManagerKeysController {
  constructor(@Inject(ManagerKeysService) private readonly keys: ManagerKeysService) {}

  @Get()
  @ApiOkResponse({ type: ManagerKeyStatusResponse })
  status(@ManagerId() managerId: string): Promise<ManagerKeyStatusResponse> {
    return this.keys.status(managerId);
  }

  @Post()
  // The body is a secret: no cache may keep it.
  @Header('Cache-Control', 'no-store')
  @ApiCreatedResponse({ type: CreatedManagerKeyResponse, description: 'Your key was created.' })
  @ApiConflictResponse({ description: KEY_EXISTS })
  @ApiNotImplementedResponse({ description: NO_MASTER_KEY })
  @ApiTooManyRequestsResponse(TOO_MANY_WRITES)
  @ApiServiceUnavailableResponse({
    description:
      'A master key rotation is running, or the API runs with a rotated master key; retry after ' +
      'Retry-After seconds.',
    headers: RETRY_AFTER_HEADER,
  })
  async create(@ManagerId() managerId: string): Promise<CreatedManagerKeyResponse> {
    return { recoveryKey: await this.keys.create(managerId) };
  }
}
