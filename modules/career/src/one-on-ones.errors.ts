import {
  EncryptionNotConfiguredError,
  NoManagerKeyError,
  NotDecryptableError,
} from '@bosco/module-sdk';
import {
  Catch,
  ConflictException,
  HttpException,
  NotFoundException,
  NotImplementedException,
  type ArgumentsHost,
  type ExceptionFilter,
} from '@nestjs/common';

/** The part of the HTTP response the filter writes (Express, through Nest). */
interface JsonResponse {
  status(code: number): { json(body: unknown): void };
}

// Stable, untranslated codes: the web app translates them.

export const personNotManaged = (): NotFoundException =>
  new NotFoundException({
    statusCode: 404,
    code: 'person_not_managed',
    message: 'No such person among the people you manage.',
  });

export const oneOnOneNotFound = (): NotFoundException =>
  new NotFoundException({
    statusCode: 404,
    code: 'one_on_one_not_found',
    message: 'No such 1:1 that you can read.',
  });

export const itemNotFound = (): NotFoundException =>
  new NotFoundException({ statusCode: 404, code: 'item_not_found', message: 'No such item.' });

export const readOnly = (): ConflictException =>
  new ConflictException({
    statusCode: 409,
    code: 'one_on_one_read_only',
    message: 'This 1:1 is archived, or not yours to change: it can only be read.',
  });

export const agendaChanged = (): ConflictException =>
  new ConflictException({
    statusCode: 409,
    code: 'agenda_changed',
    message: 'The order must list every agenda item of the 1:1 once; reload it.',
  });

export const tooManyItems = (): ConflictException =>
  new ConflictException({
    statusCode: 409,
    code: 'too_many_items',
    message: 'This list of the 1:1 is full.',
  });

/** The contract's typed crypto errors, as answers the web app can act on. */
@Catch(EncryptionNotConfiguredError, NoManagerKeyError, NotDecryptableError)
export class CareerCryptoFilter implements ExceptionFilter {
  catch(error: Error, host: ArgumentsHost): void {
    const answer = toHttp(error);
    host
      .switchToHttp()
      .getResponse<JsonResponse>()
      .status(answer.getStatus())
      .json(answer.getResponse());
  }
}

function toHttp(error: Error): HttpException {
  if (error instanceof EncryptionNotConfiguredError) {
    return new NotImplementedException({
      statusCode: 501,
      code: 'encryption_not_configured',
      message: error.message,
    });
  }
  if (error instanceof NoManagerKeyError) {
    return new ConflictException({
      statusCode: 409,
      code: 'no_manager_key',
      message: error.message,
    });
  }
  // Stored data that does not open with its author's key: moved from another record or tampered.
  return new ConflictException({
    statusCode: 409,
    code: 'one_on_one_unreadable',
    message: 'This 1:1 holds data that does not open: it was moved or altered.',
  });
}
