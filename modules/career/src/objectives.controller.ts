import {
  BadRequestException,
  Body,
  Controller,
  Delete,
  Get,
  HttpCode,
  Inject,
  Param,
  ParseIntPipe,
  ParseUUIDPipe,
  Patch,
  Post,
  Put,
  Query,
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
  ApiQuery,
  ApiTooManyRequestsResponse,
} from '@nestjs/swagger';

import {
  CreateObjectiveBody,
  KeyResultBody,
  KeyResultResponse,
  ObjectiveResponse,
  UpdateObjectiveBody,
  YEAR_MAX,
  YEAR_MIN,
} from './objectives.dto.js';
import { ObjectivesService } from './objectives.service.js';

// The OpenAPI generator is given no decorator metadata to rely on: bodies and params are explicit.
const uuidParam = (name: string) => ApiParam({ name, type: String, format: 'uuid' });
const NOT_FOUND = {
  description: 'objective_not_found (not of a person you manage now) or item_not_found.',
};
// The core's write limit answers 429 on every module write.
const TOO_MANY = {
  description: 'Too many writes from your account; retry after Retry-After seconds.',
  headers: {
    'Retry-After': { description: 'Seconds to wait before retrying.', schema: { type: 'integer' } },
  },
};

@Controller()
export class ObjectivesController {
  constructor(@Inject(ObjectivesService) private readonly objectives: ObjectivesService) {}

  @Get('people/:personId/objectives')
  @uuidParam('personId')
  @ApiQuery({ name: 'year', type: Number, required: true, minimum: YEAR_MIN, maximum: YEAR_MAX })
  @ApiOkResponse({
    type: [ObjectiveResponse],
    description: "The person's objectives for the year.",
  })
  @ApiBadRequestResponse({ description: 'Invalid id or year.' })
  @ApiNotFoundResponse({ description: 'person_not_managed.' })
  list(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Query('year', ParseIntPipe) year: number,
  ): Promise<ObjectiveResponse[]> {
    if (year < YEAR_MIN || year > YEAR_MAX) {
      throw new BadRequestException(`year must be between ${YEAR_MIN} and ${YEAR_MAX}.`);
    }
    return this.objectives.list(personId, year);
  }

  @Post('people/:personId/objectives')
  @uuidParam('personId')
  @ApiBody({ type: CreateObjectiveBody })
  @ApiCreatedResponse({ type: ObjectiveResponse, description: 'Created.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse({ description: 'person_not_managed.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  create(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Body() body: CreateObjectiveBody,
  ): Promise<ObjectiveResponse> {
    return this.objectives.create(personId, body);
  }

  @Patch('objectives/:id')
  @HttpCode(204)
  @uuidParam('id')
  @ApiBody({ type: UpdateObjectiveBody })
  @ApiNoContentResponse({ description: 'Saved.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  async update(
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: UpdateObjectiveBody,
  ): Promise<void> {
    await this.objectives.update(id, body);
  }

  @Post('objectives/:id/key-results')
  @uuidParam('id')
  @ApiBody({ type: KeyResultBody })
  @ApiCreatedResponse({ type: KeyResultResponse, description: 'Added at the end.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse({ description: 'too_many_items.' })
  @ApiTooManyRequestsResponse(TOO_MANY)
  addKeyResult(
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: KeyResultBody,
  ): Promise<KeyResultResponse> {
    return this.objectives.addKeyResult(id, body.text);
  }

  @Patch('objectives/:id/key-results/:resultId')
  @HttpCode(204)
  @uuidParam('id')
  @uuidParam('resultId')
  @ApiBody({ type: KeyResultBody })
  @ApiNoContentResponse({ description: 'Saved.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  async updateKeyResult(
    @Param('id', ParseUUIDPipe) id: string,
    @Param('resultId', ParseUUIDPipe) resultId: string,
    @Body() body: KeyResultBody,
  ): Promise<void> {
    await this.objectives.updateKeyResult(id, resultId, body.text);
  }

  @Delete('objectives/:id/key-results/:resultId')
  @HttpCode(204)
  @uuidParam('id')
  @uuidParam('resultId')
  @ApiNoContentResponse({ description: 'Removed.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  async removeKeyResult(
    @Param('id', ParseUUIDPipe) id: string,
    @Param('resultId', ParseUUIDPipe) resultId: string,
  ): Promise<void> {
    await this.objectives.removeKeyResult(id, resultId);
  }

  @Put('objectives/:id/one-on-ones/:oneOnOneId')
  @HttpCode(204)
  @uuidParam('id')
  @uuidParam('oneOnOneId')
  @ApiNoContentResponse({ description: 'Linked (again, harmlessly, if it already was).' })
  @ApiNotFoundResponse({
    description: 'objective_not_found, or one_on_one_not_found (no 1:1 of yours by that id).',
  })
  @ApiConflictResponse({
    description: 'one_on_one_not_linkable: the 1:1 is archived or about another person.',
  })
  @ApiTooManyRequestsResponse(TOO_MANY)
  async link(
    @Param('id', ParseUUIDPipe) id: string,
    @Param('oneOnOneId', ParseUUIDPipe) oneOnOneId: string,
  ): Promise<void> {
    await this.objectives.link(id, oneOnOneId);
  }

  @Delete('objectives/:id/one-on-ones/:oneOnOneId')
  @HttpCode(204)
  @uuidParam('id')
  @uuidParam('oneOnOneId')
  @ApiNoContentResponse({ description: 'Unlinked; archived 1:1s can be unlinked too.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiTooManyRequestsResponse(TOO_MANY)
  async unlink(
    @Param('id', ParseUUIDPipe) id: string,
    @Param('oneOnOneId', ParseUUIDPipe) oneOnOneId: string,
  ): Promise<void> {
    await this.objectives.unlink(id, oneOnOneId);
  }
}
