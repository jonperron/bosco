import type { NestExpressApplication } from '@nestjs/platform-express';
import type { NextFunction, Request, Response } from 'express';

/** Size bound of a people CSV import: 1 MiB, far above the row cap of a real team. */
export const PEOPLE_CSV_MAX_BYTES = 1024 * 1024;

const CODE_BY_STATUS: Readonly<Record<number, string>> = {
  413: 'payload_too_large',
  415: 'unsupported_media_type',
};

/** Body-parser errors (too large, unsupported charset) as stable codes, before any route runs. */
function bodyParserError(
  error: unknown,
  _request: Request,
  response: Response,
  next: NextFunction,
) {
  const status = error instanceof Object && 'status' in error ? error.status : undefined;
  const code = typeof status === 'number' ? CODE_BY_STATUS[status] : undefined;
  if (typeof status !== 'number' || code === undefined) {
    next(error);
    return;
  }
  response.status(status).json({ statusCode: status, code });
}

/** text/csv bodies arrive as a string, up to PEOPLE_CSV_MAX_BYTES; larger ones answer 413. */
export function registerPeopleCsvBody(app: NestExpressApplication): void {
  app.useBodyParser('text', { type: 'text/csv', limit: PEOPLE_CSV_MAX_BYTES });
  app.use(bodyParserError);
}
