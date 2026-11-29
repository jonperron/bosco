import { Module } from '@nestjs/common';

import { PeopleController } from './people.controller.js';
import { PeopleService } from './people.service.js';

/** The people a manager manages: list, create, read, update, hand over. */
@Module({
  providers: [PeopleService],
  controllers: [PeopleController],
})
export class PeopleModule {}
