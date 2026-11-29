import { Module } from '@nestjs/common';

import { RightsService } from './rights.service.js';

/** Route guards live in manager.guard.ts (ManagerRoute, ManagerId); this module adds the service. */
@Module({
  providers: [RightsService],
  exports: [RightsService],
})
export class RightsModule {}
