import { Catch, type ArgumentsHost, type ExceptionFilter } from '@nestjs/common';

import { PeopleWritesBusyError } from '@bosco/db';
import type { Response } from 'express';

/** Seconds a client should wait before retrying: the lock wait bound of @bosco/db. */
export const PEOPLE_WRITES_RETRY_AFTER_SECONDS = 5;

/** Another people write held the lock past its bound: 503, retry shortly. Fixed message, no cause. */
@Catch(PeopleWritesBusyError)
export class PeopleWritesBusyFilter implements ExceptionFilter {
  catch(error: PeopleWritesBusyError, host: ArgumentsHost): void {
    host
      .switchToHttp()
      .getResponse<Response>()
      .status(503)
      .set('Retry-After', String(PEOPLE_WRITES_RETRY_AFTER_SECONDS))
      .json({ statusCode: 503, message: error.message });
  }
}
