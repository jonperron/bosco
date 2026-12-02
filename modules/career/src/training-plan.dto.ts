import { ApiProperty, ApiPropertyOptional } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import {
  IsBoolean,
  IsIn,
  IsInt,
  IsISO8601,
  IsNotEmpty,
  IsOptional,
  IsString,
  IsUUID,
  Matches,
  Max,
  MaxLength,
  Min,
} from 'class-validator';

import {
  TRAINING_STATUSES,
  TRAINING_TYPES,
  type TrainingStatus,
  type TrainingType,
} from './training-plan.schema.js';

export const TITLE_MAX_LENGTH = 200;
export const WHEN_MAX_LENGTH = 100;
/** Bounds what one person's training plan, and one read of it, can hold. */
export const TRAINING_ITEMS_MAX = 500;
/** 10 million in the install's currency: far above any training cost or team pool. */
export const AMOUNT_MAX_CENTS = 1_000_000_000;
export const YEAR_MIN = 2000;
export const YEAR_MAX = 2100;

export const DAY = /^\d{4}-\d{2}-\d{2}$/;

const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

const level = (description: string) =>
  ApiProperty({ type: Number, minimum: 1, maximum: 5, description });

export class PlacementBody {
  @ApiProperty({ type: String, format: 'uuid' })
  @IsUUID()
  pathId!: string;

  @ApiProperty({ type: String, format: 'uuid', description: 'A level of the path.' })
  @IsUUID()
  currentLevelId!: string;

  @ApiPropertyOptional({ type: String, format: 'uuid', nullable: true, description: 'Goal.' })
  @IsOptional()
  @IsUUID()
  targetLevelId: string | null = null;

  @ApiPropertyOptional({ type: String, format: 'date', nullable: true })
  @IsOptional()
  @Matches(DAY)
  @IsISO8601({ strict: true })
  targetDate: string | null = null;
}

export class PlacementResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  pathId!: string;

  @ApiProperty({ type: String, format: 'uuid' })
  currentLevelId!: string;

  @ApiProperty({ type: String, format: 'uuid', nullable: true })
  targetLevelId!: string | null;

  @ApiProperty({ type: String, format: 'date', nullable: true })
  targetDate!: string | null;
}

export class AssessmentBody {
  @level('What the person said, as typed by you.')
  @IsInt()
  @Min(1)
  @Max(5)
  selfLevel!: number;

  @level('Your own view.')
  @IsInt()
  @Min(1)
  @Max(5)
  managerLevel!: number;

  @ApiProperty({ type: String, format: 'date' })
  @Matches(DAY)
  @IsISO8601({ strict: true })
  assessedOn!: string;
}

export class AssessmentResponse extends AssessmentBody {
  @ApiProperty({ type: String, format: 'uuid' })
  competencyId!: string;
}

export class SkillBody {
  @level('Level now.')
  @IsInt()
  @Min(1)
  @Max(5)
  nowLevel!: number;

  @level('Level to reach.')
  @IsInt()
  @Min(1)
  @Max(5)
  targetLevel!: number;

  @ApiPropertyOptional({ type: Boolean, description: 'Saved from the plan builder; false.' })
  @IsBoolean()
  draft: boolean = false;
}

export class SkillResponse extends SkillBody {
  @ApiProperty({ type: String, format: 'uuid' })
  competencyId!: string;
}

/** A whole training item: a write replaces every field. */
export class TrainingItemBody {
  @ApiProperty({ type: Number, minimum: YEAR_MIN, maximum: YEAR_MAX, description: 'Budget year.' })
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

  @ApiProperty({ type: String, enum: TRAINING_TYPES })
  @IsIn(TRAINING_TYPES)
  type!: TrainingType;

  @ApiPropertyOptional({ type: String, format: 'uuid', nullable: true, description: 'Skill.' })
  @IsOptional()
  @IsUUID()
  competencyId: string | null = null;

  @ApiPropertyOptional({ type: String, maxLength: WHEN_MAX_LENGTH, description: 'Free text.' })
  @Transform(trim)
  @IsString()
  @MaxLength(WHEN_MAX_LENGTH)
  whenText: string = '';

  @ApiPropertyOptional({
    type: Number,
    minimum: 0,
    maximum: AMOUNT_MAX_CENTS,
    nullable: true,
    description: 'In cents of BOSCO_CURRENCY; null: no cost.',
  })
  @IsOptional()
  @IsInt()
  @Min(0)
  @Max(AMOUNT_MAX_CENTS)
  costCents: number | null = null;

  @ApiPropertyOptional({
    type: String,
    format: 'uuid',
    nullable: true,
    description:
      'The team pool the cost is charged to: one of your teams, or the one already stored. ' +
      'Required with a cost, ignored without one; omitted, it keeps the stored team, else ' +
      "defaults to the person's team when they are in exactly one of yours.",
  })
  @IsOptional()
  @IsUUID()
  budgetTeamId?: string | null;

  @ApiProperty({ type: String, enum: TRAINING_STATUSES })
  @IsIn(TRAINING_STATUSES)
  status!: TrainingStatus;

  @ApiPropertyOptional({ type: Boolean, description: 'Saved from the plan builder; false.' })
  @IsBoolean()
  draft: boolean = false;
}

export class TrainingItemResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: Number })
  year!: number;

  @ApiProperty({ type: String })
  title!: string;

  @ApiProperty({ type: String, enum: TRAINING_TYPES })
  type!: TrainingType;

  @ApiProperty({ type: String, format: 'uuid', nullable: true })
  competencyId!: string | null;

  @ApiProperty({ type: String })
  whenText!: string;

  @ApiProperty({ type: Number, nullable: true })
  costCents!: number | null;

  @ApiProperty({ type: String, format: 'uuid', nullable: true })
  budgetTeamId!: string | null;

  @ApiProperty({ type: String, enum: TRAINING_STATUSES })
  status!: TrainingStatus;

  @ApiProperty({ type: Boolean })
  draft!: boolean;
}

export class TeamBudgetBody {
  @ApiProperty({ type: Number, minimum: 0, maximum: AMOUNT_MAX_CENTS, description: 'In cents.' })
  @IsInt()
  @Min(0)
  @Max(AMOUNT_MAX_CENTS)
  allocatedCents!: number;
}

/** One team pool for one year: team totals only, never per person. */
export class TeamBudgetResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  teamId!: string;

  @ApiProperty({ type: Number })
  year!: number;

  @ApiProperty({ type: String, description: 'BOSCO_CURRENCY, ISO 4217.' })
  currency!: string;

  @ApiProperty({ type: Number, nullable: true, description: 'Null until you set it.' })
  allocatedCents!: number | null;

  @ApiProperty({ type: Number, description: 'Confirmed items done or in progress.' })
  spentCents!: number;

  @ApiProperty({ type: Number, description: 'Confirmed planned items.' })
  plannedCents!: number;
}
