import {
  Body,
  Controller,
  Delete,
  Get,
  HttpCode,
  Inject,
  Param,
  ParseIntPipe,
  ParseUUIDPipe,
  Post,
  Put,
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
} from '@nestjs/swagger';

import {
  TeamBudgetBody,
  TeamBudgetResponse,
  TrainingItemBody,
  TrainingItemResponse,
  YEAR_MAX,
  YEAR_MIN,
} from './training-plan.dto.js';
import { invalidYear } from './training-plan.errors.js';
import { TrainingService } from './training.service.js';

// The OpenAPI generator is given no decorator metadata to rely on: bodies and params are explicit.
const uuidParam = (name: string) => ApiParam({ name, type: String, format: 'uuid' });
const yearParam = () =>
  ApiParam({ name: 'year', schema: { type: 'integer', minimum: YEAR_MIN, maximum: YEAR_MAX } });
const ITEM_WRITE_NOT_FOUND = {
  description:
    'person_not_managed, training_item_not_found, competency_not_found (the skill), or ' +
    'team_not_found (budgetTeamId is not one of your teams).',
};
const BAD_ITEM = {
  description: 'Invalid body, or budget_team_required: a cost with no team pool to charge.',
};
const CHARGE_LOCKED = {
  description:
    'training_charge_locked: charged to a team pool that is not yours; cost, status, year and ' +
    'draft stay, and only a planned item may move to one of your teams or be removed.',
};
const NOT_YOUR_TEAM = { description: 'team_not_found: not one of your teams.' };

function budgetYear(year: number): number {
  if (year < YEAR_MIN || year > YEAR_MAX) throw invalidYear();
  return year;
}

@Controller()
export class TrainingController {
  constructor(@Inject(TrainingService) private readonly training: TrainingService) {}

  @Get('people/:personId/training-items')
  @uuidParam('personId')
  @ApiOkResponse({ type: [TrainingItemResponse], description: 'Latest year first.' })
  @ApiNotFoundResponse({ description: 'person_not_managed: not someone you manage now.' })
  listItems(@Param('personId', ParseUUIDPipe) personId: string): Promise<TrainingItemResponse[]> {
    return this.training.listItems(personId);
  }

  @Post('people/:personId/training-items')
  @uuidParam('personId')
  @ApiBody({ type: TrainingItemBody })
  @ApiCreatedResponse({ type: TrainingItemResponse, description: 'Added.' })
  @ApiBadRequestResponse(BAD_ITEM)
  @ApiNotFoundResponse(ITEM_WRITE_NOT_FOUND)
  @ApiConflictResponse({ description: 'too_many_training_items.' })
  createItem(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Body() body: TrainingItemBody,
  ): Promise<TrainingItemResponse> {
    return this.training.createItem(personId, body);
  }

  @Put('people/:personId/training-items/:id')
  @uuidParam('personId')
  @uuidParam('id')
  @ApiBody({ type: TrainingItemBody })
  @ApiOkResponse({ type: TrainingItemResponse, description: 'Every field replaced.' })
  @ApiBadRequestResponse(BAD_ITEM)
  @ApiNotFoundResponse(ITEM_WRITE_NOT_FOUND)
  @ApiConflictResponse(CHARGE_LOCKED)
  updateItem(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: TrainingItemBody,
  ): Promise<TrainingItemResponse> {
    return this.training.updateItem(personId, id, body);
  }

  @Delete('people/:personId/training-items/:id')
  @HttpCode(204)
  @uuidParam('personId')
  @uuidParam('id')
  @ApiNoContentResponse({ description: 'Removed.' })
  @ApiNotFoundResponse({ description: 'person_not_managed, or training_item_not_found.' })
  @ApiConflictResponse(CHARGE_LOCKED)
  async removeItem(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Param('id', ParseUUIDPipe) id: string,
  ): Promise<void> {
    await this.training.removeItem(personId, id);
  }

  @Get('teams/:teamId/budgets/:year')
  @uuidParam('teamId')
  @yearParam()
  @ApiOkResponse({
    type: TeamBudgetResponse,
    description: 'The pool and its totals, computed from the confirmed items charged to it.',
  })
  @ApiBadRequestResponse({ description: 'invalid_year.' })
  @ApiNotFoundResponse(NOT_YOUR_TEAM)
  readBudget(
    @Param('teamId', ParseUUIDPipe) teamId: string,
    @Param('year', ParseIntPipe) year: number,
  ): Promise<TeamBudgetResponse> {
    return this.training.readBudget(teamId, budgetYear(year));
  }

  @Put('teams/:teamId/budgets/:year')
  @uuidParam('teamId')
  @yearParam()
  @ApiBody({ type: TeamBudgetBody })
  @ApiOkResponse({ type: TeamBudgetResponse, description: 'Allocated amount saved.' })
  @ApiBadRequestResponse({ description: 'Invalid body, or invalid_year.' })
  @ApiNotFoundResponse(NOT_YOUR_TEAM)
  setBudget(
    @Param('teamId', ParseUUIDPipe) teamId: string,
    @Param('year', ParseIntPipe) year: number,
    @Body() body: TeamBudgetBody,
  ): Promise<TeamBudgetResponse> {
    return this.training.setBudget(teamId, budgetYear(year), body.allocatedCents);
  }
}
