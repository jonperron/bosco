import { ApiProperty, ApiPropertyOptional } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import {
  IsEmail,
  IsNotEmpty,
  IsString,
  IsUUID,
  Matches,
  MaxLength,
  ValidateIf,
} from 'class-validator';

const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

// null is validated, not skipped as IsOptional would: the columns are not null.
const isPresent = (_object: object, value: unknown): boolean => value !== undefined;

// Control and format characters (bidi marks and overrides, zero-width and tag characters) and
// line separators would make a name display misleadingly. ZWJ and ZWNJ stay allowed: some
// scripts need them in names.
const NO_CONTROL_CHARACTER = /^(?:[^\p{Cc}\p{Cf}\p{Zl}\p{Zp}]|[\u200c\u200d])*$/u;

// A name of only joiners, blank symbols or marks would display as empty.
const HAS_LETTER_OR_NUMBER = /[\p{L}\p{N}]/u;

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
  @ApiProperty({ type: String, maxLength: 200, example: 'Sam Doe' })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(200)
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
  @ApiPropertyOptional({ type: String, maxLength: 200, example: 'Sam Doe' })
  @ValidateIf(isPresent)
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(200)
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

export class HandoverBody {
  @ApiProperty({
    type: String,
    format: 'uuid',
    description: 'Person id of the new manager: a person linked to a manager account.',
  })
  @IsUUID()
  toManagerId!: string;
}
