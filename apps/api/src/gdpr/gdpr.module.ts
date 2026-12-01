import { Module } from '@nestjs/common';

import { CryptoModule } from '../crypto/crypto.module.js';
import { RightsModule } from '../rights/rights.module.js';
import { PersonEraseController } from './person-erase.controller.js';
import { PersonEraseService } from './person-erase.service.js';
import { PersonExportController } from './person-export.controller.js';
import { PersonExportService } from './person-export.service.js';
import { RetentionService } from './retention.service.js';

/** GDPR (lot 8): export and erasure of one person's data, core and modules; retention purge. */
@Module({
  imports: [CryptoModule, RightsModule],
  providers: [PersonExportService, PersonEraseService, RetentionService],
  controllers: [PersonExportController, PersonEraseController],
})
export class GdprModule {}
