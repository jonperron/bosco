import { Inject, Injectable } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';

import type { Database } from '@bosco/db';

import type { Env } from '../config/env.js';
import { DATABASE } from '../database/database.module.js';
import { canReadArchivedOneOnOne, type ArchivedOneOnOne } from './one-on-one.js';

/** The rights that depend on the install's settings, for the features and modules to ask. */
@Injectable()
export class RightsService {
  private readonly sharing: boolean;

  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(ConfigService) config: ConfigService<Env, true>,
  ) {
    this.sharing = config.get('ONE_ON_ONE_SHARING', { infer: true });
  }

  canReadArchivedOneOnOne(note: ArchivedOneOnOne): Promise<boolean> {
    return canReadArchivedOneOnOne(this.db, this.sharing, note);
  }
}
