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
  ApiNotImplementedResponse,
  ApiOkResponse,
  ApiParam,
} from '@nestjs/swagger';

import {
  ActionItemResponse,
  ActionItemStateBody,
  AgendaItemResponse,
  CreateOneOnOneBody,
  ItemTextBody,
  OneOnOneResponse,
  OneOnOneSummaryResponse,
  ReorderAgendaBody,
  UpdateOneOnOneBody,
} from './one-on-ones.dto.js';
import { CareerCryptoFilter } from './one-on-ones.errors.js';
import { OneOnOnesService } from './one-on-ones.service.js';

// The OpenAPI generator is given no decorator metadata to rely on: bodies and params are explicit.
const uuidParam = (name: string) => ApiParam({ name, type: String, format: 'uuid' });
const NOT_FOUND = { description: 'No such 1:1 or item that you can read (code in the body).' };
const READ_ONLY = {
  description:
    'one_on_one_read_only (archived, or not yours), agenda_changed, too_many_items or ' +
    'no_manager_key (create your encryption key first), or one_on_one_unreadable (stored data ' +
    'that does not open: moved or altered).',
};
const NO_ENCRYPTION = { description: 'encryption_not_configured: the install has no master key.' };

@Controller()
@UseFilters(CareerCryptoFilter)
export class OneOnOnesController {
  constructor(@Inject(OneOnOnesService) private readonly oneOnOnes: OneOnOnesService) {}

  @Get('people/:personId/one-on-ones')
  @uuidParam('personId')
  @ApiOkResponse({
    type: [OneOnOneSummaryResponse],
    description:
      "The person's 1:1s you can read, latest first: yours, and with ONE_ON_ONE_SHARING on, " +
      'the archived ones of their previous managers.',
  })
  @ApiNotFoundResponse({ description: 'person_not_managed: not yours, and no 1:1 of yours.' })
  list(@Param('personId', ParseUUIDPipe) personId: string): Promise<OneOnOneSummaryResponse[]> {
    return this.oneOnOnes.list(personId);
  }

  @Post('people/:personId/one-on-ones')
  @uuidParam('personId')
  @ApiBody({ type: CreateOneOnOneBody })
  @ApiCreatedResponse({ type: OneOnOneResponse, description: 'Created, written by you.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse({ description: 'person_not_managed.' })
  create(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Body() body: CreateOneOnOneBody,
  ): Promise<OneOnOneResponse> {
    return this.oneOnOnes.create(personId, body.scheduledAt);
  }

  @Get('one-on-ones/:id')
  @uuidParam('id')
  @ApiOkResponse({ type: OneOnOneResponse, description: 'Decrypted with its author key.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  @ApiNotImplementedResponse(NO_ENCRYPTION)
  read(@Param('id', ParseUUIDPipe) id: string): Promise<OneOnOneResponse> {
    return this.oneOnOnes.read(id);
  }

  @Patch('one-on-ones/:id')
  @HttpCode(204)
  @uuidParam('id')
  @ApiBody({ type: UpdateOneOnOneBody })
  @ApiNoContentResponse({ description: 'Saved; notes and summary encrypted with your key.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  @ApiNotImplementedResponse(NO_ENCRYPTION)
  async update(
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: UpdateOneOnOneBody,
  ): Promise<void> {
    await this.oneOnOnes.update(id, body);
  }

  @Post('one-on-ones/:id/agenda')
  @uuidParam('id')
  @ApiBody({ type: ItemTextBody })
  @ApiCreatedResponse({ type: AgendaItemResponse, description: 'Added at the end.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  @ApiNotImplementedResponse(NO_ENCRYPTION)
  addAgendaItem(
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: ItemTextBody,
  ): Promise<AgendaItemResponse> {
    return this.oneOnOnes.addAgendaItem(id, body.text);
  }

  @Put('one-on-ones/:id/agenda/order')
  @HttpCode(204)
  @uuidParam('id')
  @ApiBody({ type: ReorderAgendaBody })
  @ApiNoContentResponse({ description: 'Reordered.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  async reorderAgenda(
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: ReorderAgendaBody,
  ): Promise<void> {
    await this.oneOnOnes.reorderAgenda(id, body.itemIds);
  }

  @Delete('one-on-ones/:id/agenda/:itemId')
  @HttpCode(204)
  @uuidParam('id')
  @uuidParam('itemId')
  @ApiNoContentResponse({ description: 'Removed.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  async removeAgendaItem(
    @Param('id', ParseUUIDPipe) id: string,
    @Param('itemId', ParseUUIDPipe) itemId: string,
  ): Promise<void> {
    await this.oneOnOnes.removeAgendaItem(id, itemId);
  }

  @Post('one-on-ones/:id/action-items')
  @uuidParam('id')
  @ApiBody({ type: ItemTextBody })
  @ApiCreatedResponse({ type: ActionItemResponse, description: 'Added, not done.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  @ApiNotImplementedResponse(NO_ENCRYPTION)
  addActionItem(
    @Param('id', ParseUUIDPipe) id: string,
    @Body() body: ItemTextBody,
  ): Promise<ActionItemResponse> {
    return this.oneOnOnes.addActionItem(id, body.text);
  }

  @Patch('one-on-ones/:id/action-items/:itemId')
  @HttpCode(204)
  @uuidParam('id')
  @uuidParam('itemId')
  @ApiBody({ type: ActionItemStateBody })
  @ApiNoContentResponse({ description: 'Ticked done, or back to open.' })
  @ApiBadRequestResponse({ description: 'Invalid body.' })
  @ApiNotFoundResponse(NOT_FOUND)
  @ApiConflictResponse(READ_ONLY)
  async setActionItemDone(
    @Param('id', ParseUUIDPipe) id: string,
    @Param('itemId', ParseUUIDPipe) itemId: string,
    @Body() body: ActionItemStateBody,
  ): Promise<void> {
    await this.oneOnOnes.setActionItemDone(id, itemId, body.done);
  }
}
