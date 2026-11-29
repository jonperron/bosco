import { UnprocessableEntityException } from '@nestjs/common';
import { plainToInstance } from 'class-transformer';
import { validateSync } from 'class-validator';

import { CsvSyntaxError, parseCsv, type ManagedPersonInput } from '@bosco/db';

import { CreatePersonBody } from './people.dto.js';

/** The only columns, in any order: a manager change goes through the handover route. */
const COLUMNS = ['display_name', 'email'];
export const MAX_IMPORT_ROWS = 5000;
const MAX_PROBLEMS = 100;

/** Stable codes, translated by the web app; a problem never quotes a value. */
export type PeopleCsvProblemCode =
  | 'csv_syntax'
  | 'empty_file'
  | 'invalid_header'
  | 'too_many_rows'
  | 'field_count'
  | 'display_name_invalid'
  | 'email_invalid'
  | 'email_duplicate'
  | 'not_managed';

export interface PeopleCsvProblem {
  readonly line: number;
  readonly code: PeopleCsvProblemCode;
}

export interface PeopleCsvRow extends ManagedPersonInput {
  readonly line: number;
}

/** 422 for the whole file, listing at most MAX_PROBLEMS problems. */
export function invalidPeopleCsv(problems: readonly PeopleCsvProblem[]): never {
  throw new UnprocessableEntityException({
    statusCode: 422,
    code: 'people_csv_invalid',
    problems: problems.slice(0, MAX_PROBLEMS),
  });
}

/** Physical lines allowed, blank ones included: bounds what parseCsv materializes. */
const MAX_IMPORT_LINES = 2 * MAX_IMPORT_ROWS;

/** Refuses a file padded with blank lines before parseCsv builds one record per line. */
function rejectPaddedFile(text: string): void {
  // The separators parseCsv knows: CRLF, a lone CR, a lone LF.
  const lineBreak = /\r\n|\r|\n/g;
  let breaks = 0;
  while (lineBreak.test(text)) {
    breaks += 1;
    if (breaks > MAX_IMPORT_LINES) invalidPeopleCsv([{ line: breaks + 1, code: 'too_many_rows' }]);
  }
}

/**
 * Reads a people CSV: a header naming exactly display_name and email, then one person per row,
 * each checked with the rules of the people routes (CreatePersonBody). Throws a 422 listing every
 * problem; the database is not read here.
 */
export function readPeopleCsv(text: string): PeopleCsvRow[] {
  rejectPaddedFile(text);
  let records;
  try {
    records = parseCsv(text);
  } catch (error) {
    if (error instanceof CsvSyntaxError)
      invalidPeopleCsv([{ line: error.line, code: 'csv_syntax' }]);
    throw error;
  }
  const blank = (fields: readonly string[]) => fields.length === 1 && fields[0]?.trim() === '';
  const [header, ...body] = records.filter((record) => !blank(record.fields));
  if (!header) invalidPeopleCsv([{ line: 1, code: 'empty_file' }]);
  const names = header.fields.map((name) => name.trim().toLowerCase());
  const exact = names.length === COLUMNS.length && COLUMNS.every((name) => names.includes(name));
  if (!exact) invalidPeopleCsv([{ line: header.line, code: 'invalid_header' }]);
  const tooMany = body[MAX_IMPORT_ROWS];
  if (tooMany) invalidPeopleCsv([{ line: tooMany.line, code: 'too_many_rows' }]);

  const problems: PeopleCsvProblem[] = [];
  const rows: PeopleCsvRow[] = [];
  const seen = new Set<string>();
  for (const { line, fields } of body) {
    if (fields.length !== names.length) {
      problems.push({ line, code: 'field_count' });
      continue;
    }
    const value = (name: string) => fields[names.indexOf(name)] ?? '';
    // On the raw value, so a duplicate of an invalid row is reported too.
    const key = value('email').trim().toLowerCase();
    if (key !== '' && seen.has(key)) problems.push({ line, code: 'email_duplicate' });
    seen.add(key);
    const candidate = plainToInstance(CreatePersonBody, {
      displayName: value('display_name'),
      email: value('email'),
    });
    const errors = validateSync(candidate);
    if (errors.length > 0) {
      for (const { property } of errors) {
        problems.push({
          line,
          code: property === 'email' ? 'email_invalid' : 'display_name_invalid',
        });
      }
      continue;
    }
    rows.push({ line, displayName: candidate.displayName, email: candidate.email });
  }
  if (problems.length > 0) invalidPeopleCsv(problems);
  return rows;
}
