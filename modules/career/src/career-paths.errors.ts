import {
  Catch,
  ConflictException,
  NotFoundException,
  type ArgumentsHost,
  type ExceptionFilter,
} from '@nestjs/common';

// Stable, untranslated codes: the web app translates them.

const notFound = (code: string, message: string) =>
  new NotFoundException({ statusCode: 404, code, message });

const conflict = (code: string, message: string) =>
  new ConflictException({ statusCode: 409, code, message });

export const pathNotFound = () => notFound('path_not_found', 'No such career path.');

export const levelNotFound = () => notFound('level_not_found', 'No such level in this path.');

export const competencyNotFound = () =>
  notFound('competency_not_found', 'No such competency in this path.');

export const cellNotFound = () =>
  notFound('cell_not_found', 'This cell of the matrix is not filled in yet.');

export const pathInUse = () =>
  conflict('path_in_use', 'People are placed on this path, assessed or training on it.');

export const levelInUse = () =>
  conflict('level_in_use', 'People are placed at this level, or aim for it.');

export const competencyInUse = () =>
  conflict('competency_in_use', 'Assessments, skills to grow or training items name it.');

export const orderChanged = () =>
  conflict('order_changed', 'The order must list every item of the path once; reload it.');

export const tooManyPaths = () => conflict('too_many_paths', 'This install holds the most paths.');

export const tooManyLevels = () => conflict('too_many_levels', 'This path holds the most levels.');

export const tooManyCompetencies = () =>
  conflict('too_many_competencies', 'This path holds the most competencies.');

/** Seconds to wait for a path lock, and to tell a client to wait before it retries. */
export const PATH_LOCK_SECONDS = 5;

/** Another change held the path past PATH_LOCK_SECONDS. */
export class PathBusyError extends Error {
  constructor() {
    super('Another change to this path is in progress; try again shortly.');
    this.name = 'PathBusyError';
  }
}

/** The part of the HTTP response the filter writes (Express, through Nest). */
interface JsonResponse {
  status(code: number): { set(name: string, value: string): { json(body: unknown): void } };
}

/** 503 with Retry-After, as the core answers a busy lock. */
@Catch(PathBusyError)
export class PathBusyFilter implements ExceptionFilter {
  catch(error: PathBusyError, host: ArgumentsHost): void {
    host
      .switchToHttp()
      .getResponse<JsonResponse>()
      .status(503)
      .set('Retry-After', String(PATH_LOCK_SECONDS))
      .json({ statusCode: 503, code: 'path_busy', message: error.message });
  }
}
