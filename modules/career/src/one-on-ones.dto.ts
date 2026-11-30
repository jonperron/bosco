import { ApiProperty, ApiPropertyOptional } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import {
  ArrayMaxSize,
  ArrayUnique,
  IsArray,
  IsBoolean,
  IsISO8601,
  IsNotEmpty,
  IsString,
  IsUUID,
  MaxLength,
  ValidateIf,
} from 'class-validator';

export const NOTES_MAX_LENGTH = 20_000;
export const ITEM_MAX_LENGTH = 500;
/** Items per list of one 1:1: bounds the decryptions a read makes. */
export const ITEMS_MAX = 100;

const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

// null is validated, not skipped as IsOptional would: a given field must hold a value.
const isPresent = (_object: object, value: unknown): boolean => value !== undefined;

export class AgendaItemResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  text!: string;

  @ApiProperty({ type: String, enum: ['manual', 'plan_builder'] })
  source!: 'manual' | 'plan_builder';
}

export class ActionItemResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  text!: string;

  @ApiProperty({ type: String, format: 'date-time', nullable: true })
  doneAt!: string | null;
}

/** A 1:1 as listed: nothing decrypted. */
export class OneOnOneSummaryResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String, format: 'uuid' })
  personId!: string;

  @ApiProperty({ type: String, format: 'date-time' })
  scheduledAt!: string;

  @ApiProperty({ type: String, format: 'date-time', nullable: true })
  archivedAt!: string | null;

  @ApiProperty({
    type: Boolean,
    description: 'True unless you wrote it and still manage the person: it can only be read.',
  })
  readOnly!: boolean;

  @ApiProperty({ type: Number })
  actionItemCount!: number;
}

export class OneOnOneResponse extends OneOnOneSummaryResponse {
  @ApiProperty({ type: String })
  privateNotes!: string;

  @ApiProperty({ type: String })
  sharedSummary!: string;

  @ApiProperty({ type: [AgendaItemResponse] })
  agenda!: AgendaItemResponse[];

  @ApiProperty({ type: [ActionItemResponse] })
  actionItems!: ActionItemResponse[];
}

export class CreateOneOnOneBody {
  @ApiProperty({ type: String, format: 'date-time' })
  @IsISO8601({ strict: true })
  scheduledAt!: string;
}

/** Only the fields given change. */
export class UpdateOneOnOneBody {
  @ApiPropertyOptional({ type: String, format: 'date-time' })
  @ValidateIf(isPresent)
  @IsISO8601({ strict: true })
  scheduledAt?: string;

  @ApiPropertyOptional({ type: String, maxLength: NOTES_MAX_LENGTH })
  @ValidateIf(isPresent)
  @IsString()
  @MaxLength(NOTES_MAX_LENGTH)
  privateNotes?: string;

  @ApiPropertyOptional({ type: String, maxLength: NOTES_MAX_LENGTH })
  @ValidateIf(isPresent)
  @IsString()
  @MaxLength(NOTES_MAX_LENGTH)
  sharedSummary?: string;
}

export class ItemTextBody {
  @ApiProperty({ type: String, minLength: 1, maxLength: ITEM_MAX_LENGTH })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(ITEM_MAX_LENGTH)
  text!: string;
}

export class ReorderAgendaBody {
  @ApiProperty({
    type: [String],
    format: 'uuid',
    maxItems: ITEMS_MAX,
    description: 'Every agenda item id of the 1:1, once each, in the new order.',
  })
  @IsArray()
  @ArrayMaxSize(ITEMS_MAX)
  @ArrayUnique()
  @IsUUID('all', { each: true })
  itemIds!: string[];
}

export class ActionItemStateBody {
  @ApiProperty({ type: Boolean })
  @IsBoolean()
  done!: boolean;
}
