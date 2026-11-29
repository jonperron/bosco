import { Module } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';

import type { Env } from '../config/env.js';
import { ManagerKeysController } from './manager-keys.controller.js';
import { ManagerKeysService } from './manager-keys.service.js';
import { loadConfiguredMasterKey, MASTER_KEY } from './master-key.js';

/** Manager keys and the in-process encrypt/decrypt service; the master key loads at startup. */
@Module({
  providers: [
    {
      provide: MASTER_KEY,
      inject: [ConfigService],
      useFactory: (config: ConfigService<Env, true>) =>
        loadConfiguredMasterKey(config.get('BOSCO_MASTER_KEY_FILE', { infer: true })),
    },
    ManagerKeysService,
  ],
  controllers: [ManagerKeysController],
  exports: [ManagerKeysService],
})
export class CryptoModule {}
