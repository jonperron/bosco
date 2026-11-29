import { ApiProperty, ApiPropertyOptional } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import { IsEmail, IsNotEmpty, IsString, Matches, MaxLength, ValidateIf } from 'class-validator';

import {
  DISPLAY_NAME_MAX_LENGTH,
  HAS_LETTER_OR_NUMBER,
  NO_CONTROL_CHARACTER,
} from './display-name.js';

export const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

// null is validated, not skipped as IsOptional would: the columns are not null.
const isPresent = (_object: object, value: unknown): boolean => value !== undefined;

// ASCII only, as the CSV import: JS toLowerCase() and Postgres lower() then agree.
const ASCII_EMAIL = /^[!-~]+$/;

/** A person the signed-in manager manages. */
export class PersonResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String, example: 'Sam Doe' })
  displayName!: string;

  @ApiProperty({ type: String, example: 'sam.doe@example.com' })
  email!: string;
}

export class CreatePersonBody {
  @ApiProperty({ type: String, maxLength: DISPLAY_NAME_MAX_LENGTH, example: 'Sam Doe' })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(DISPLAY_NAME_MAX_LENGTH)
  @Matches(NO_CONTROL_CHARACTER, {
    message: 'displayName must not contain control or format characters',
  })
  @Matches(HAS_LETTER_OR_NUMBER, { message: 'displayName must contain a letter or a number' })
  displayName!: string;

  @ApiProperty({ type: String, format: 'email', maxLength: 320, example: 'sam.doe@example.com' })
  @Transform(trim)
  @IsEmail()
  @Matches(ASCII_EMAIL, { message: 'email must be ASCII' })
  @MaxLength(320)
  email!: string;
}

/** Only the fields given change. */
export class UpdatePersonBody {
  @ApiPropertyOptional({ type: String, maxLength: DISPLAY_NAME_MAX_LENGTH, example: 'Sam Doe' })
  @ValidateIf(isPresent)
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(DISPLAY_NAME_MAX_LENGTH)
  @Matches(NO_CONTROL_CHARACTER, {
    message: 'displayName must not contain control or format characters',
  })
  @Matches(HAS_LETTER_OR_NUMBER, { message: 'displayName must contain a letter or a number' })
  displayName?: string;

  @ApiPropertyOptional({ type: String, format: 'email', maxLength: 320 })
  @ValidateIf(isPresent)
  @Transform(trim)
  @IsEmail()
  @Matches(ASCII_EMAIL, { message: 'email must be ASCII' })
  @MaxLength(320)
  email?: string;
}

/** What a people CSV import wrote. */
export class PeopleImportResponse {
  @ApiProperty({ type: Number, description: 'People created, managed by you.' })
  created!: number;

  @ApiProperty({ type: Number, description: 'People you manage whose name changed.' })
  updated!: number;
}

export class HandoverBody {
  @ApiProperty({
    type: String,
    format: 'email',
    maxLength: 320,
    example: 'alex.doe@example.com',
    description: 'Email of the new manager: an account that signed in (case-insensitive).',
  })
  @Transform(trim)
  @IsEmail()
  @Matches(ASCII_EMAIL, { message: 'toManagerEmail must be ASCII' })
  @MaxLength(320)
  toManagerEmail!: string;
}
