import { Module } from '@nestjs/common';

import { CryptoModule } from '../crypto/crypto.module.js';
import { PersonExportController } from './person-export.controller.js';
import { PersonExportService } from './person-export.service.js';

/** GDPR (lot 8): export of one person's data, core and modules. */
@Module({
  imports: [CryptoModule],
  providers: [PersonExportService],
  controllers: [PersonExportController],
})
export class GdprModule {}
