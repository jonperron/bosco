import { ConflictException, NotFoundException } from '@nestjs/common';

export const objectiveNotFound = (): NotFoundException =>
  new NotFoundException({
    statusCode: 404,
    code: 'objective_not_found',
    message: 'No such objective of a person you manage.',
  });

export const oneOnOneNotLinkable = (): ConflictException =>
  new ConflictException({
    statusCode: 409,
    code: 'one_on_one_not_linkable',
    message: 'Only an active 1:1 of yours with the same person can be linked.',
  });

export const tooManyKeyResults = (): ConflictException =>
  new ConflictException({
    statusCode: 409,
    code: 'too_many_items',
    message: 'This objective has as many key results as it can hold.',
  });
