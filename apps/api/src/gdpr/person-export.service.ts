import { Inject, Injectable, NotFoundException } from '@nestjs/common';
import { ConfigService } from '@nestjs/config';
import { ModuleRef } from '@nestjs/core';

import { appendAuditEntry, readPersonCoreExport, type Database } from '@bosco/db';
import type { ModuleManifest } from '@bosco/module-sdk';

import type { Env } from '../config/env.js';

import { ManagerKeysService } from '../crypto/manager-keys.service.js';
import { DATABASE } from '../database/database.module.js';
import { buildCoreContract } from '../modules/core-contract.js';
import { ENABLED_MODULES, ModuleJobs } from '../modules/module-jobs.js';
import { NOT_MANAGED } from '../people/people.service.js';
import { RightsService } from '../rights/rights.service.js';
import type { PersonExportResponse } from './person-export.dto.js';

/** GDPR export of one person (lot 8): the core rows and each enabled module's part. */
@Injectable()
export class PersonExportService {
  constructor(
    @Inject(DATABASE) private readonly db: Database,
    @Inject(ENABLED_MODULES) private readonly enabled: readonly ModuleManifest[],
    private readonly keys: ManagerKeysService,
    private readonly jobs: ModuleJobs,
    private readonly rights: RightsService,
    private readonly moduleRef: ModuleRef,
    @Inject(ConfigService) private readonly config: ConfigService<Env, true>,
  ) {}

  /** For the person's current manager, or the person themselves; 404 for anyone else. */
  async export(managerId: string, personId: string): Promise<PersonExportResponse> {
    const core = await readPersonCoreExport(this.db, managerId, personId);
    if (core === null) throw new NotFoundException(NOT_MANAGED);
    const modules: [string, unknown][] = [];
    for (const manifest of this.enabled) {
      if (manifest.gdpr === undefined) continue;
      const hooks = this.moduleRef.get(manifest.gdpr, { strict: false });
      // Bound to the exporting manager: a note they cannot decrypt stays out of the export.
      const contract = buildCoreContract({
        module: manifest,
        db: this.db,
        keys: this.keys,
        jobs: this.jobs,
        rights: this.rights,
        managerId: () => managerId,
        currency: this.config.get('BOSCO_CURRENCY', { infer: true }),
      });
      modules.push([manifest.name, await hooks.export(personId, contract)]);
    }
    // No export without a trace: the file is returned only once the entry is stored.
    await appendAuditEntry(this.db, {
      actorPersonId: managerId,
      action: 'export',
      subjectPersonId: personId,
    });
    return {
      exportedAt: new Date(),
      ...core,
      modules: Object.fromEntries(modules),
    };
  }
}
