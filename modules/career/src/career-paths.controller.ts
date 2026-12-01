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
  Put,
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

import {
  CareerCellResponse,
  CareerCompetencyResponse,
  CareerLevelResponse,
  CareerPathResponse,
  CareerPathSummaryResponse,
  CellBody,
  CompetencyBody,
  NameBody,
  ReorderCompetenciesBody,
  ReorderLevelsBody,
} from './career-paths.dto.js';
import { PathBusyFilter } from './career-paths.errors.js';
import { CareerPathsService } from './career-paths.service.js';

// The OpenAPI generator is given no decorator metadata to rely on: bodies and params are explicit.
const uuidParam = (name: string) => ApiParam({ name, type: String, format: 'uuid' });
const PATH = 'career-paths/:pathId';
const LEVEL = `${PATH}/levels/:levelId`;
const COMPETENCY = `${PATH}/competencies/:competencyId`;
const CELL = `${PATH}/cells/:levelId/:competencyId`;
const PATH_NOT_FOUND = { description: 'path_not_found.' };
const LEVEL_NOT_FOUND = { description: 'path_not_found or level_not_found.' };
const COMPETENCY_NOT_FOUND = { description: 'path_not_found or competency_not_found.' };
const INVALID = { description: 'Invalid body or id.' };
const RETRY_AFTER = {
  'Retry-After': { description: 'Seconds to wait before retrying.', schema: { type: 'integer' } },
};
const BUSY = {
  description: 'path_busy: another change held the path too long; retry after Retry-After.',
  headers: RETRY_AFTER,
};
// The core's write limit answers 429 on every module write.
const TOO_MANY = {
  description: 'Too many writes from your account; retry after Retry-After seconds.',
  headers: RETRY_AFTER,
};

/** Career paths and their matrix, shared by the install: every manager reads and edits them. */
@Controller()
@UseFilters(PathBusyFilter)
export class CareerPathsController {
  constructor(@Inject(CareerPathsService) private readonly paths: CareerPathsService) {}

  @Get('career-paths')
  @ApiOkResponse({ type: [CareerPathSummaryResponse], description: 'Every path, by name.' })
  list(): Promise<CareerPathSummaryResponse[]> {
    return this.paths.list();
  }

  @Post('career-paths')
  @ApiBody({ type: NameBody })
  @ApiCreatedResponse({ type: CareerPathResponse, description: 'Created, empty.' })
  @ApiBadRequestResponse(INVALID)
  @ApiConflictResponse({ description: 'too_many_paths.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  create(@Body() body: NameBody): Promise<CareerPathResponse> {
    return this.paths.create(body.name);
  }

  @Get(PATH)
  @uuidParam('pathId')
  @ApiOkResponse({ type: CareerPathResponse, description: 'The path and its matrix.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  read(@Param('pathId', ParseUUIDPipe) pathId: string): Promise<CareerPathResponse> {
    return this.paths.read(pathId);
  }

  @Patch(PATH)
  @HttpCode(204)
  @uuidParam('pathId')
  @ApiBody({ type: NameBody })
  @ApiNoContentResponse({ description: 'Renamed.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async rename(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Body() body: NameBody,
  ): Promise<void> {
    await this.paths.rename(pathId, body.name);
  }

  @Delete(PATH)
  @HttpCode(204)
  @uuidParam('pathId')
  @ApiNoContentResponse({ description: 'Removed, with its levels, competencies and cells.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  @ApiConflictResponse({
    description:
      'path_in_use: people are placed on it, or assessed or training on its competencies.',
  })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async remove(@Param('pathId', ParseUUIDPipe) pathId: string): Promise<void> {
    await this.paths.remove(pathId);
  }

  @Post(`${PATH}/levels`)
  @uuidParam('pathId')
  @ApiBody({ type: NameBody })
  @ApiCreatedResponse({ type: CareerLevelResponse, description: 'Added as the highest level.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  @ApiConflictResponse({ description: 'too_many_levels.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  addLevel(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Body() body: NameBody,
  ): Promise<CareerLevelResponse> {
    return this.paths.addLevel(pathId, body.name);
  }

  // Declared before LEVEL so that "order" is never read as a level id.
  @Put(`${PATH}/levels/order`)
  @HttpCode(204)
  @uuidParam('pathId')
  @ApiBody({ type: ReorderLevelsBody })
  @ApiNoContentResponse({ description: 'Reordered.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  @ApiConflictResponse({ description: 'order_changed: the list is not every level once.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async reorderLevels(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Body() body: ReorderLevelsBody,
  ): Promise<void> {
    await this.paths.reorderLevels(pathId, body.levelIds);
  }

  @Patch(LEVEL)
  @HttpCode(204)
  @uuidParam('pathId')
  @uuidParam('levelId')
  @ApiBody({ type: NameBody })
  @ApiNoContentResponse({ description: 'Renamed.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(LEVEL_NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async renameLevel(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Param('levelId', ParseUUIDPipe) levelId: string,
    @Body() body: NameBody,
  ): Promise<void> {
    await this.paths.renameLevel(pathId, levelId, body.name);
  }

  @Delete(LEVEL)
  @HttpCode(204)
  @uuidParam('pathId')
  @uuidParam('levelId')
  @ApiNoContentResponse({ description: 'Removed, with its cells.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(LEVEL_NOT_FOUND)
  @ApiConflictResponse({ description: 'level_in_use: people are placed at it or aim for it.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async removeLevel(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Param('levelId', ParseUUIDPipe) levelId: string,
  ): Promise<void> {
    await this.paths.removeLevel(pathId, levelId);
  }

  @Post(`${PATH}/competencies`)
  @uuidParam('pathId')
  @ApiBody({ type: CompetencyBody })
  @ApiCreatedResponse({ type: CareerCompetencyResponse, description: 'Added at the end.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  @ApiConflictResponse({ description: 'too_many_competencies.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  addCompetency(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Body() body: CompetencyBody,
  ): Promise<CareerCompetencyResponse> {
    return this.paths.addCompetency(pathId, body);
  }

  @Put(`${PATH}/competencies/order`)
  @HttpCode(204)
  @uuidParam('pathId')
  @ApiBody({ type: ReorderCompetenciesBody })
  @ApiNoContentResponse({ description: 'Reordered.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(PATH_NOT_FOUND)
  @ApiConflictResponse({ description: 'order_changed: the list is not every competency once.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async reorderCompetencies(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Body() body: ReorderCompetenciesBody,
  ): Promise<void> {
    await this.paths.reorderCompetencies(pathId, body.competencyIds);
  }

  @Patch(COMPETENCY)
  @HttpCode(204)
  @uuidParam('pathId')
  @uuidParam('competencyId')
  @ApiBody({ type: CompetencyBody })
  @ApiNoContentResponse({ description: 'Renamed; the hint is replaced too.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(COMPETENCY_NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async renameCompetency(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
    @Body() body: CompetencyBody,
  ): Promise<void> {
    await this.paths.renameCompetency(pathId, competencyId, body);
  }

  @Delete(COMPETENCY)
  @HttpCode(204)
  @uuidParam('pathId')
  @uuidParam('competencyId')
  @ApiNoContentResponse({ description: 'Removed, with its cells.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse(COMPETENCY_NOT_FOUND)
  @ApiConflictResponse({
    description: 'competency_in_use: assessments, skills to grow or training items name it.',
  })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  async removeCompetency(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
  ): Promise<void> {
    await this.paths.removeCompetency(pathId, competencyId);
  }

  @Get(CELL)
  @uuidParam('pathId')
  @uuidParam('levelId')
  @uuidParam('competencyId')
  @ApiOkResponse({ type: CareerCellResponse })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse({ description: 'level_not_found, competency_not_found or cell_not_found.' })
  readCell(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Param('levelId', ParseUUIDPipe) levelId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
  ): Promise<CareerCellResponse> {
    return this.paths.readCell(pathId, levelId, competencyId);
  }

  @Put(CELL)
  @uuidParam('pathId')
  @uuidParam('levelId')
  @uuidParam('competencyId')
  @ApiBody({ type: CellBody })
  @ApiOkResponse({ type: CareerCellResponse, description: 'Saved, filled in if it was empty.' })
  @ApiBadRequestResponse(INVALID)
  @ApiNotFoundResponse({ description: 'path_not_found, level_not_found or competency_not_found.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  @ApiServiceUnavailableResponse(BUSY)
  updateCell(
    @Param('pathId', ParseUUIDPipe) pathId: string,
    @Param('levelId', ParseUUIDPipe) levelId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
    @Body() body: CellBody,
  ): Promise<CareerCellResponse> {
    return this.paths.updateCell(pathId, levelId, competencyId, body);
  }
}
