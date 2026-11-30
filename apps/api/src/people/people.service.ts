import {
  ConflictException,
  Inject,
  Injectable,
  NotFoundException,
  UnprocessableEntityException,
} from '@nestjs/common';

import {
  createManagedPerson,
  findManagedPerson,
  handOverPerson,
  HandoverRefusedError,
  importManagedPeople,
  isManagedBy,
  LinkedPersonEmailError,
  listManagedPersons,
  ManagerCycleError,
  NotManagedPeopleError,
  PersonEmailConflictError,
  updateManagedPerson,
  type Database,
  type Person,
} from '@bosco/db';

import { DATABASE } from '../database/database.module.js';
import { ModuleJobs } from '../modules/module-jobs.js';
import { invalidPeopleCsv, readPeopleCsv } from './people-csv.js';
import type { PeopleImportResponse, PersonResponse } from './people.dto.js';

/** Same answer for a person who does not exist and one the manager does not manage. */
export const NOT_MANAGED = 'No such person among the people you manage.';

export const NOT_ELIGIBLE = 'No manager who can take over has this email.';

const toResponse = ({ id, displayName, email }: Person): PersonResponse => ({
  id,
  displayName,
  email,
});

// Known leaks, accepted at lot 5: a 409 tells the manager that some person holds this email; on a
// handover, 422 and 409 tell the person's manager whether an email is a manager account and
// whether that manager reports to the person; a 409 on an email change, whether the person signs
// in.
const EMAIL_TAKEN = 'This email already belongs to another person.';

function rethrowEmailConflict(error: unknown): never {
  if (error instanceof PersonEmailConflictError) throw new ConflictException(EMAIL_TAKEN);
  if (error instanceof LinkedPersonEmailError) throw new ConflictException(error.message);
  throw error;
}

/** The people of the signed-in manager: only those whose current attachment names them. */
@Injectable()
export class PeopleService {
  constructor(
    @Inject(DATABASE) private readonly db: Database,
    private readonly moduleJobs: ModuleJobs,
  ) {}

  async list(managerId: string): Promise<PersonResponse[]> {
    return (await listManagedPersons(this.db, managerId)).map(toResponse);
  }

  async read(managerId: string, personId: string): Promise<PersonResponse> {
    const found = await findManagedPerson(this.db, managerId, personId);
    if (found === null) throw new NotFoundException(NOT_MANAGED);
    return toResponse(found);
  }

  async create(
    managerId: string,
    input: { displayName: string; email: string },
  ): Promise<PersonResponse> {
    const created = await createManagedPerson(this.db, managerId, input).catch(
      rethrowEmailConflict,
    );
    return toResponse(created);
  }

  async update(
    managerId: string,
    personId: string,
    changes: { displayName?: string; email?: string },
  ): Promise<PersonResponse> {
    const updated = await updateManagedPerson(this.db, managerId, personId, changes).catch(
      rethrowEmailConflict,
    );
    if (updated === null) throw new NotFoundException(NOT_MANAGED);
    return toResponse(updated);
  }

  /**
   * Creates the new people of the file under the manager and renames the ones they manage. A
   * row naming anyone else refuses the whole file with not_managed, which does not say who
   * manages them. Only the first such line is reported: one existence probe per request, as the
   * create route.
   */
  async importCsv(managerId: string, csv: string): Promise<PeopleImportResponse> {
    const rows = readPeopleCsv(csv);
    try {
      return await importManagedPeople(this.db, managerId, rows);
    } catch (error) {
      if (error instanceof NotManagedPeopleError) {
        const first = error.indexes[0] ?? 0;
        invalidPeopleCsv([{ line: rows[first]?.line ?? 0, code: 'not_managed' }]);
      }
      throw error;
    }
  }

  async handOver(managerId: string, personId: string, toManagerEmail: string): Promise<void> {
    // First, so a caller who is not the manager gets 404 whatever the new manager named.
    if (!(await isManagedBy(this.db, personId, managerId))) {
      throw new NotFoundException(NOT_MANAGED);
    }
    try {
      // The event joins the handover's transaction: a rolled back handover publishes nothing.
      await handOverPerson(
        this.db,
        { personId, fromManagerId: managerId, toManagerEmail },
        (tx, ids) => this.moduleJobs.publish(tx, 'person.handed-over', ids),
      );
    } catch (error) {
      if (error instanceof HandoverRefusedError) {
        // A concurrent handover ended the attachment since the check above.
        if (error.reason === 'not_current_manager') throw new NotFoundException(NOT_MANAGED);
        // One body for no account, an unlinked one, the caller and the person: the web app
        // translates the code.
        throw new UnprocessableEntityException({
          statusCode: 422,
          code: error.reason,
          message: NOT_ELIGIBLE,
        });
      }
      if (error instanceof ManagerCycleError) {
        throw new ConflictException('The new manager reports to this person, directly or not.');
      }
      throw error;
    }
  }
}
