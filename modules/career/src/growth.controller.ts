import {
  Body,
  Controller,
  Delete,
  Get,
  HttpCode,
  Inject,
  Param,
  ParseUUIDPipe,
  Put,
} from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiBody,
  ApiNoContentResponse,
  ApiNotFoundResponse,
  ApiOkResponse,
  ApiParam,
} from '@nestjs/swagger';

import { GrowthService } from './growth.service.js';
import {
  AssessmentBody,
  AssessmentResponse,
  PlacementBody,
  PlacementResponse,
  SkillBody,
  SkillResponse,
} from './training-plan.dto.js';

// The OpenAPI generator is given no decorator metadata to rely on: bodies and params are explicit.
const uuidParam = (name: string) => ApiParam({ name, type: String, format: 'uuid' });
const NOT_MANAGED = { description: 'person_not_managed: not someone you manage now.' };
const NOT_FOUND = {
  description: 'person_not_managed, or the named row (code in the body) does not exist.',
};

@Controller()
export class GrowthController {
  constructor(@Inject(GrowthService) private readonly growth: GrowthService) {}

  @Get('people/:personId/placement')
  @uuidParam('personId')
  @ApiOkResponse({ type: PlacementResponse, description: 'Their path, level and goal.' })
  @ApiNotFoundResponse({ description: 'person_not_managed, or placement_not_found.' })
  readPlacement(@Param('personId', ParseUUIDPipe) personId: string): Promise<PlacementResponse> {
    return this.growth.readPlacement(personId);
  }

  @Put('people/:personId/placement')
  @uuidParam('personId')
  @ApiBody({ type: PlacementBody })
  @ApiOkResponse({ type: PlacementResponse, description: 'Saved.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse({
    description: 'person_not_managed, path_not_found, or level_not_found (not in the path).',
  })
  setPlacement(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Body() body: PlacementBody,
  ): Promise<PlacementResponse> {
    return this.growth.setPlacement(personId, body);
  }

  @Delete('people/:personId/placement')
  @HttpCode(204)
  @uuidParam('personId')
  @ApiNoContentResponse({ description: 'Taken off the path.' })
  @ApiNotFoundResponse({ description: 'person_not_managed, or placement_not_found.' })
  async removePlacement(@Param('personId', ParseUUIDPipe) personId: string): Promise<void> {
    await this.growth.removePlacement(personId);
  }

  @Get('people/:personId/assessments')
  @uuidParam('personId')
  @ApiOkResponse({ type: [AssessmentResponse], description: 'One per assessed competency.' })
  @ApiNotFoundResponse(NOT_MANAGED)
  listAssessments(
    @Param('personId', ParseUUIDPipe) personId: string,
  ): Promise<AssessmentResponse[]> {
    return this.growth.listAssessments(personId);
  }

  @Put('people/:personId/assessments/:competencyId')
  @uuidParam('personId')
  @uuidParam('competencyId')
  @ApiBody({ type: AssessmentBody })
  @ApiOkResponse({ type: AssessmentResponse, description: 'Saved, replacing the last one.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  setAssessment(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
    @Body() body: AssessmentBody,
  ): Promise<AssessmentResponse> {
    return this.growth.setAssessment(personId, competencyId, body);
  }

  @Delete('people/:personId/assessments/:competencyId')
  @HttpCode(204)
  @uuidParam('personId')
  @uuidParam('competencyId')
  @ApiNoContentResponse({ description: 'Removed.' })
  @ApiNotFoundResponse(NOT_FOUND)
  async removeAssessment(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
  ): Promise<void> {
    await this.growth.removeAssessment(personId, competencyId);
  }

  @Get('people/:personId/skills')
  @uuidParam('personId')
  @ApiOkResponse({ type: [SkillResponse], description: 'Skills to grow, now and target level.' })
  @ApiNotFoundResponse(NOT_MANAGED)
  listSkills(@Param('personId', ParseUUIDPipe) personId: string): Promise<SkillResponse[]> {
    return this.growth.listSkills(personId);
  }

  @Put('people/:personId/skills/:competencyId')
  @uuidParam('personId')
  @uuidParam('competencyId')
  @ApiBody({ type: SkillBody })
  @ApiOkResponse({ type: SkillResponse, description: 'Saved.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  setSkill(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
    @Body() body: SkillBody,
  ): Promise<SkillResponse> {
    return this.growth.setSkill(personId, competencyId, body);
  }

  @Delete('people/:personId/skills/:competencyId')
  @HttpCode(204)
  @uuidParam('personId')
  @uuidParam('competencyId')
  @ApiNoContentResponse({ description: 'Removed.' })
  @ApiNotFoundResponse(NOT_FOUND)
  async removeSkill(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Param('competencyId', ParseUUIDPipe) competencyId: string,
  ): Promise<void> {
    await this.growth.removeSkill(personId, competencyId);
  }
}
