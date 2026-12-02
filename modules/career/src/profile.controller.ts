import { Controller, Get, Inject, Param, ParseUUIDPipe } from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiNotFoundResponse,
  ApiOkResponse,
  ApiParam,
} from '@nestjs/swagger';

import { CareerProfileResponse } from './profile.dto.js';
import { ProfileService } from './profile.service.js';

@Controller()
export class ProfileController {
  constructor(@Inject(ProfileService) private readonly profile: ProfileService) {}

  @Get('people/:personId/profile')
  @ApiParam({ name: 'personId', type: String, format: 'uuid' })
  @ApiOkResponse({
    type: CareerProfileResponse,
    description: 'Counts of their career records and the objectives they completed.',
  })
  @ApiBadRequestResponse({ description: 'Invalid id.' })
  @ApiNotFoundResponse({ description: 'person_not_managed: not someone you manage now.' })
  read(@Param('personId', ParseUUIDPipe) personId: string): Promise<CareerProfileResponse> {
    return this.profile.read(personId);
  }
}
