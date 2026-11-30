import {
  Controller,
  ForbiddenException,
  Get,
  Inject,
  Injectable,
  NotFoundException,
  Param,
  Post,
  Query,
  UseGuards,
  type CanActivate,
  type ExecutionContext,
} from '@nestjs/common';
import { asc } from 'drizzle-orm';
import { pgTable, serial, text } from 'drizzle-orm/pg-core';

import {
  CORE_CONTRACT,
  MODULE_DATABASE,
  type ContractPerson,
  type CoreContract,
  type ModuleDatabase,
} from '@bosco/module-sdk';

// Unqualified: the module role's search_path resolves it to module_fixture.item.
const item = pgTable('item', { id: serial('id').primaryKey(), label: text('label').notNull() });

/** A module's own guard: the core's session and manager guards must have run before it. */
@Injectable()
class AfterCoreGuard implements CanActivate {
  canActivate(context: ExecutionContext): boolean {
    const request = context.switchToHttp().getRequest<{ managerId?: unknown }>();
    if (typeof request.managerId !== 'string') throw new ForbiddenException('core guards skipped');
    return true;
  }
}

@Controller()
@UseGuards(AfterCoreGuard)
export class FixtureController {
  constructor(
    @Inject(CORE_CONTRACT) private readonly core: CoreContract,
    @Inject(MODULE_DATABASE) private readonly db: ModuleDatabase,
  ) {}

  @Get('people')
  people(): Promise<ContractPerson[]> {
    return this.core.people.list();
  }

  @Get('people/:id')
  async person(@Param('id') id: string): Promise<ContractPerson> {
    const found = await this.core.people.find(id);
    if (found === null) throw new NotFoundException();
    return found;
  }

  /** Queues the `record` job; `claim` puts a manager id in the job data, which must not count. */
  @Post('jobs/:personId')
  async enqueue(
    @Param('personId') personId: string,
    @Query('claim') claim?: string,
  ): Promise<void> {
    await this.core.jobs.enqueue('record', { personId, managerId: claim ?? null });
  }

  @Get('items')
  items(): Promise<{ label: string }[]> {
    return this.db.select({ label: item.label }).from(item).orderBy(asc(item.id));
  }
}
