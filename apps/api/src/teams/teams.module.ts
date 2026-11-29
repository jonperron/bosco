import { Module } from '@nestjs/common';

import { TeamsController } from './teams.controller.js';
import { TeamsService } from './teams.service.js';

/** The teams a manager owns: list, create, read with members, rename, add and end members. */
@Module({
  providers: [TeamsService],
  controllers: [TeamsController],
})
export class TeamsModule {}
