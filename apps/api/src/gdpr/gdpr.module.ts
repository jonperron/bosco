import { Module } from '@nestjs/common';

import { CryptoModule } from '../crypto/crypto.module.js';
import { RightsModule } from '../rights/rights.module.js';
import { PersonEraseController } from './person-erase.controller.js';
import { PersonEraseService } from './person-erase.service.js';
import { PersonExportController } from './person-export.controller.js';
import { PersonExportService } from './person-export.service.js';

/** GDPR (lot 8): export and erasure of one person's data, core and modules. */
@Module({
  imports: [CryptoModule, RightsModule],
  providers: [PersonExportService, PersonEraseService],
  controllers: [PersonExportController, PersonEraseController],
})
export class GdprModule {}
