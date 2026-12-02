import { BadRequestException, ConflictException, NotFoundException } from '@nestjs/common';

// Stable, untranslated codes: the web app translates them.

const notFound = (code: string, message: string) =>
  new NotFoundException({ statusCode: 404, code, message });

export const placementNotFound = () =>
  notFound('placement_not_found', 'This person is not on a career path yet.');

export const assessmentNotFound = () =>
  notFound('assessment_not_found', 'No assessment of this competency for this person.');

export const skillNotFound = () =>
  notFound('skill_not_found', 'This competency is not a skill to grow for this person.');

export const trainingItemNotFound = () =>
  notFound('training_item_not_found', 'No such training item for this person.');

export const teamNotFound = () => notFound('team_not_found', 'No such team of yours.');

export const budgetTeamRequired = () =>
  new BadRequestException({
    statusCode: 400,
    code: 'budget_team_required',
    message: 'A cost needs the team pool it is charged to: name one of your teams.',
  });

export const invalidYear = () =>
  new BadRequestException({
    statusCode: 400,
    code: 'invalid_year',
    message: 'The year is out of range.',
  });

export const tooManyTrainingItems = () =>
  new ConflictException({
    statusCode: 409,
    code: 'too_many_training_items',
    message: "This person's training plan holds the most items.",
  });

export const trainingChargeLocked = () =>
  new ConflictException({
    statusCode: 409,
    code: 'training_charge_locked',
    message:
      'This item is charged to a team pool that is not yours: its cost, status, year and draft ' +
      'stay as they are. A planned item can move to one of your teams; spent money stays.',
  });

export const skillNotPickable = () =>
  new ConflictException({
    statusCode: 409,
    code: 'skill_not_pickable',
    message: 'Pick only competencies of the path with a positive gap.',
  });

/** Whether Postgres refused the statement on a foreign key (23503): a referenced row is gone. */
export function isForeignKeyViolation(error: unknown): boolean {
  const cause: unknown = error instanceof Error ? error.cause : error;
  return cause instanceof Object && 'code' in cause && cause.code === '23503';
}
