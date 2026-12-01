import { ApiProperty, ApiPropertyOptional } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import {
  IsIn,
  IsInt,
  IsISO8601,
  IsNotEmpty,
  IsString,
  Matches,
  Max,
  MaxLength,
  Min,
  ValidateIf,
} from 'class-validator';

import { OBJECTIVE_STATUSES, type ObjectiveStatus } from './schema.js';

export const TITLE_MAX_LENGTH = 200;
export const KEY_RESULT_MAX_LENGTH = 500;
export const KEY_RESULTS_MAX = 20;
export const YEAR_MIN = 2000;
export const YEAR_MAX = 2100;
const DAY = /^\d{4}-\d{2}-\d{2}$/;

const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

// null is validated, not skipped as IsOptional would: a given field must hold a value.
const isPresent = (_object: object, value: unknown): boolean => value !== undefined;
// Except where null clears the field.
const isSet = (_object: object, value: unknown): boolean => value !== undefined && value !== null;

export class KeyResultResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  text!: string;
}

export class ObjectiveResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String, format: 'uuid' })
  personId!: string;

  @ApiProperty({ type: Number })
  year!: number;

  @ApiProperty({ type: String })
  title!: string;

  @ApiProperty({ type: String, format: 'date', nullable: true })
  dueOn!: string | null;

  @ApiProperty({ type: String, format: 'date' })
  setOn!: string;

  @ApiProperty({
    type: String,
    format: 'date',
    nullable: true,
    description: 'The day the status became done or carried_over; null while open.',
  })
  closedOn!: string | null;

  @ApiProperty({ type: String, enum: OBJECTIVE_STATUSES })
  status!: ObjectiveStatus;

  @ApiProperty({ type: Number, minimum: 0, maximum: 100 })
  progress!: number;

  @ApiProperty({ type: [KeyResultResponse] })
  keyResults!: KeyResultResponse[];

  @ApiProperty({
    type: [String],
    format: 'uuid',
    description: 'The 1:1s it was discussed in; archived ones stay linked.',
  })
  oneOnOneIds!: string[];

  @ApiProperty({ type: String, format: 'date-time' })
  updatedAt!: string;
}

export class CreateObjectiveBody {
  @ApiProperty({ type: Number, minimum: YEAR_MIN, maximum: YEAR_MAX })
  @IsInt()
  @Min(YEAR_MIN)
  @Max(YEAR_MAX)
  year!: number;

  @ApiProperty({ type: String, minLength: 1, maxLength: TITLE_MAX_LENGTH })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(TITLE_MAX_LENGTH)
  title!: string;

  @ApiPropertyOptional({ type: String, format: 'date', nullable: true })
  @ValidateIf(isSet)
  @Matches(DAY)
  @IsISO8601({ strict: true })
  dueOn?: string | null;

  @ApiPropertyOptional({ type: String, enum: OBJECTIVE_STATUSES, default: 'on_track' })
  @ValidateIf(isPresent)
  @IsIn(OBJECTIVE_STATUSES)
  status?: ObjectiveStatus;

  @ApiPropertyOptional({ type: Number, minimum: 0, maximum: 100, default: 0 })
  @ValidateIf(isPresent)
  @IsInt()
  @Min(0)
  @Max(100)
  progress?: number;
}

/** Only the fields given change; a null dueOn clears it. */
export class UpdateObjectiveBody {
  @ApiPropertyOptional({ type: Number, minimum: YEAR_MIN, maximum: YEAR_MAX })
  @ValidateIf(isPresent)
  @IsInt()
  @Min(YEAR_MIN)
  @Max(YEAR_MAX)
  year?: number;

  @ApiPropertyOptional({ type: String, minLength: 1, maxLength: TITLE_MAX_LENGTH })
  @ValidateIf(isPresent)
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(TITLE_MAX_LENGTH)
  title?: string;

  @ApiPropertyOptional({ type: String, format: 'date', nullable: true })
  @ValidateIf(isSet)
  @Matches(DAY)
  @IsISO8601({ strict: true })
  dueOn?: string | null;

  @ApiPropertyOptional({
    type: String,
    enum: OBJECTIVE_STATUSES,
    description:
      'done or carried_over sets closedOn to today unless already closed; the others clear it.',
  })
  @ValidateIf(isPresent)
  @IsIn(OBJECTIVE_STATUSES)
  status?: ObjectiveStatus;

  @ApiPropertyOptional({ type: Number, minimum: 0, maximum: 100 })
  @ValidateIf(isPresent)
  @IsInt()
  @Min(0)
  @Max(100)
  progress?: number;
}

export class KeyResultBody {
  @ApiProperty({ type: String, minLength: 1, maxLength: KEY_RESULT_MAX_LENGTH })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(KEY_RESULT_MAX_LENGTH)
  text!: string;
}
