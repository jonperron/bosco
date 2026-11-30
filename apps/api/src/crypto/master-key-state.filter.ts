import { Catch, Logger, type ArgumentsHost, type ExceptionFilter } from '@nestjs/common';

import { MasterKeyBusyError, MasterKeyMismatchError } from '@bosco/db';
import type { Response } from 'express';

/** Seconds a client should wait before retrying: the master key lock bound of @bosco/db. */
export const MASTER_KEY_RETRY_AFTER_SECONDS = 5;

/** A rotation holds the master key state, or this process runs with a rotated key: 503. */
@Catch(MasterKeyBusyError, MasterKeyMismatchError)
export class MasterKeyStateFilter implements ExceptionFilter {
  private readonly logger = new Logger(MasterKeyStateFilter.name);
  private mismatchReported = false;

  catch(error: MasterKeyBusyError | MasterKeyMismatchError, host: ArgumentsHost): void {
    if (error instanceof MasterKeyMismatchError) {
      const message = 'The master key was rotated: restart the API with the new key file';
      // Error once per process; every later request is the same condition, so warn only.
      if (this.mismatchReported) {
        this.logger.warn(message);
      } else {
        this.logger.error(message);
      }
      this.mismatchReported = true;
    } else {
      this.logger.warn('Master key state busy: answered 503');
    }
    host
      .switchToHttp()
      .getResponse<Response>()
      .status(503)
      .set('Retry-After', String(MASTER_KEY_RETRY_AFTER_SECONDS))
      .json({ statusCode: 503, code: error.code, message: error.message });
  }
}
