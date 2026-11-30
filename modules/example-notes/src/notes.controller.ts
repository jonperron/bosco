import { Body, Controller, Get, Inject, Param, ParseUUIDPipe, Post } from '@nestjs/common';
import {
  ApiConflictResponse,
  ApiCreatedResponse,
  ApiNotFoundResponse,
  ApiNotImplementedResponse,
  ApiOkResponse,
} from '@nestjs/swagger';

import { CreateNoteBody, NoteResponse } from './note.dto.js';
import { NO_ENCRYPTION, NO_KEY, NotesService } from './notes.service.js';

/** 1:1 notes on one person; the core mounts it under /api/modules/example-notes/. */
@Controller('people/:personId/notes')
export class NotesController {
  constructor(@Inject(NotesService) private readonly notes: NotesService) {}

  @Get()
  @ApiOkResponse({
    type: [NoteResponse],
    description: 'Your notes on the person, and with sharing on the archived ones you may read.',
  })
  @ApiConflictResponse({ description: NO_KEY })
  @ApiNotImplementedResponse({ description: NO_ENCRYPTION })
  list(@Param('personId', ParseUUIDPipe) personId: string): Promise<NoteResponse[]> {
    return this.notes.list(personId);
  }

  @Post()
  @ApiCreatedResponse({ type: NoteResponse })
  @ApiNotFoundResponse({ description: 'You do not manage this person.' })
  @ApiConflictResponse({ description: NO_KEY })
  @ApiNotImplementedResponse({ description: NO_ENCRYPTION })
  add(
    @Param('personId', ParseUUIDPipe) personId: string,
    @Body() body: CreateNoteBody,
  ): Promise<NoteResponse> {
    return this.notes.add(personId, body.text);
  }
}
