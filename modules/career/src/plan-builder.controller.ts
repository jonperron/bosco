import {
  Body,
  Controller,
  Get,
  Inject,
  Param,
  ParseUUIDPipe,
  Post,
  Query,
  UseFilters,
} from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiBody,
  ApiConflictResponse,
  ApiCreatedResponse,
  ApiNotFoundResponse,
  ApiNotImplementedResponse,
  ApiOkResponse,
  ApiParam,
} from '@nestjs/swagger';

import { CareerCryptoFilter } from './one-on-ones.errors.js';
import { GapQuery, GapResponse, PlanBody, PlanResponse } from './plan-builder.dto.js';
import { PlanBuilderService } from './plan-builder.service.js';

// The OpenAPI generator is given no decorator metadata to rely on: bodies and params are explicit.
const personParam = ApiParam({ name: 'personId', type: String, format: 'uuid' });
const NOT_FOUND = {
  description: 'person_not_managed, path_not_found, or level_not_found (not in the path).',
};

@Controller()
@UseFilters(CareerCryptoFilter)
export class PlanBuilderController {
  constructor(@Inject(PlanBuilderService) private readonly plans: PlanBuilderService) {}

  @Get('people/:personId/plan-builder/gap')
  @personParam
  @ApiOkResponse({ type: GapResponse, description: 'Per competency of the path, the gap.' })
  @ApiBadRequestResponse({ description: 'Invalid query.' })
  @ApiNotFoundResponse(NOT_FOUND)
  gap(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Query() query: GapQuery,
  ): Promise<GapResponse> {
    return this.plans.gap(personId, query);
  }

  @Post('people/:personId/plan-builder')
  @personParam
  @ApiBody({ type: PlanBody })
  @ApiCreatedResponse({
    type: PlanResponse,
    description: 'Draft skills and training items saved, one agenda item added to the next 1:1.',
  })
  @ApiBadRequestResponse({ description: 'Invalid body, or budget_team_required.' })
  @ApiNotFoundResponse({
    description: `${NOT_FOUND.description} Or competency_not_found, team_not_found.`,
  })
  @ApiConflictResponse({
    description:
      'skill_not_pickable, no_manager_key, too_many_items (agenda of the next 1:1 full), ' +
      'too_many_training_items, one_on_one_read_only. Nothing is written.',
  })
  @ApiNotImplementedResponse({ description: 'encryption_not_configured.' })
  save(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Body() body: PlanBody,
  ): Promise<PlanResponse> {
    return this.plans.save(personId, body);
  }
}
