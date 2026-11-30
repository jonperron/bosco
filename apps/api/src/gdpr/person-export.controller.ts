import { Controller, Get, Header, Inject, Param, ParseUUIDPipe } from '@nestjs/common';
import {
  ApiBadRequestResponse,
  ApiNotFoundResponse,
  ApiOkResponse,
  ApiParam,
  ApiProduces,
} from '@nestjs/swagger';

import { NOT_MANAGED } from '../people/people.service.js';
import { ManagerId, ManagerRoute } from '../rights/manager.guard.js';
import { PersonExportResponse } from './person-export.dto.js';
import { PersonExportService } from './person-export.service.js';

@Controller('people')
@ManagerRoute()
export class PersonExportController {
  constructor(@Inject(PersonExportService) private readonly exports: PersonExportService) {}

  @Get(':id/export')
  @Header('Content-Disposition', 'attachment; filename="bosco-person-export.json"')
  @Header('Cache-Control', 'no-store')
  @ApiProduces('application/json')
  @ApiParam({ name: 'id', type: String, format: 'uuid' })
  @ApiBadRequestResponse({ description: 'Invalid id.' })
  @ApiOkResponse({
    type: PersonExportResponse,
    description:
      'GDPR export of a person you manage now, or of yourself, as a JSON file. Encrypted ' +
      'records you cannot decrypt are left out. Each export is written to the audit log.',
  })
  @ApiNotFoundResponse({ description: NOT_MANAGED })
  export(
    @ManagerId() managerId: string,
    @Param('id', ParseUUIDPipe) id: string,
  ): Promise<PersonExportResponse> {
    return this.exports.export(managerId, id);
  }
}
