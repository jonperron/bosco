import { Controller, Get, Header, Inject, Post } from '@nestjs/common';
import {
  ApiConflictResponse,
  ApiCreatedResponse,
  ApiOkResponse,
  ApiNotImplementedResponse,
  ApiTooManyRequestsResponse,
} from '@nestjs/swagger';

import { TOO_MANY_WRITES } from '../auth/session.guard.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import { CreatedManagerKeyResponse, ManagerKeyStatusResponse } from './manager-keys.dto.js';
import { KEY_EXISTS, ManagerKeysService, NO_MASTER_KEY } from './manager-keys.service.js';

/** The signed-in manager's own encryption key: whether it exists, and its one-time creation. */
@Controller('manager-key')
@ManagerRoute()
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
  async create(@ManagerId() managerId: string): Promise<CreatedManagerKeyResponse> {
    return { recoveryKey: await this.keys.create(managerId) };
  }
}
