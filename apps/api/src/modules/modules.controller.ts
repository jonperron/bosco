import { Controller, Get, Inject } from '@nestjs/common';
import { ApiOkResponse, ApiProperty } from '@nestjs/swagger';

import type { ModuleManifest } from '@bosco/module-sdk';

import { ManagerRoute } from '../rights/manager.guard.js';
import { ENABLED_MODULES } from './module-jobs.js';

export class EnabledModulesResponse {
  @ApiProperty({
    type: [String],
    description: 'Names of the modules BOSCO_MODULES enables, so the app shows their screens.',
  })
  enabled!: string[];
}

/** Which modules this install runs: a disabled module's routes answer 404. */
@Controller('modules')
@ManagerRoute()
export class ModulesController {
  constructor(@Inject(ENABLED_MODULES) private readonly modules: readonly ModuleManifest[]) {}

  @Get()
  @ApiOkResponse({ type: EnabledModulesResponse })
  list(): EnabledModulesResponse {
    return { enabled: this.modules.map((module) => module.name) };
  }
}
