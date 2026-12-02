import { ApiProperty, OmitType } from '@nestjs/swagger';
import { Transform, Type } from 'class-transformer';
import {
  ArrayMaxSize,
  ArrayUnique,
  IsArray,
  IsISO8601,
  IsNotEmpty,
  IsString,
  IsUUID,
  Matches,
  MaxLength,
  ValidateIf,
  ValidateNested,
} from 'class-validator';

import { ITEM_MAX_LENGTH } from './one-on-ones.dto.js';
import { DAY, SkillResponse, TrainingItemBody, TrainingItemResponse } from './training-plan.dto.js';

/** Skills picked in one plan (openwiki/modules/career.md, 2.6 step 3). */
export const PICKS_MAX = 4;
/** Training items added in one plan. */
export const PLAN_ITEMS_MAX = 20;

const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

/** Postgres returns ids in lowercase: compare and deduplicate them in that form. */
const lowercase = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.toLowerCase() : value;
const lowercaseEach = ({ value }: { value: unknown }): unknown =>
  Array.isArray(value) ? value.map((item: unknown) => lowercase({ value: item })) : value;

const uuid = (description: string) => ApiProperty({ type: String, format: 'uuid', description });

export class GapQuery {
  @uuid('The career path.')
  @Transform(lowercase)
  @IsUUID()
  pathId!: string;

  @uuid('A level of the path: where the person is now.')
  @Transform(lowercase)
  @IsUUID()
  currentLevelId!: string;

  @uuid('A level of the path: the target, whose expected levels the gaps are measured to.')
  @Transform(lowercase)
  @IsUUID()
  targetLevelId!: string;
}

export class GapRowResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  competencyId!: string;

  @ApiProperty({ type: String })
  name!: string;

  @ApiProperty({ type: Number, nullable: true, description: 'Null: not assessed.' })
  selfLevel!: number | null;

  @ApiProperty({ type: Number, nullable: true, description: 'Null: not assessed.' })
  managerLevel!: number | null;

  @ApiProperty({ type: String, format: 'date', nullable: true })
  assessedOn!: string | null;

  @ApiProperty({ type: Number, nullable: true, description: 'At the target; null: not set.' })
  expectedLevel!: number | null;

  @ApiProperty({
    type: Number,
    nullable: true,
    description:
      'expectedLevel - min(selfLevel, managerLevel); null when the competency is not assessed ' +
      'or has no expected level at the target. Only a positive gap can be picked.',
  })
  gap!: number | null;

  @ApiProperty({ type: Boolean, description: 'Self and manager levels differ by one or more.' })
  talkItThrough!: boolean;
}

export class GapResponse extends GapQuery {
  @ApiProperty({ type: [GapRowResponse], description: 'One per competency, in path order.' })
  rows!: GapRowResponse[];
}

/** A training item added in the flow: always saved as a draft. */
export class PlanTrainingItem extends OmitType(TrainingItemBody, ['draft'] as const) {}

/** The plan, with the person's placement it writes: path, levels and target date. */
export class PlanBody extends GapQuery {
  // Required, nullable: an omitted key would silently clear a date set earlier.
  @ApiProperty({
    type: String,
    format: 'date',
    nullable: true,
    description: "The placement's target date; null for none. The save writes the placement.",
  })
  @ValidateIf((_body: unknown, value: unknown) => value !== null)
  @Matches(DAY)
  @IsISO8601({ strict: true })
  targetDate!: string | null;

  @ApiProperty({
    type: [String],
    maxItems: PICKS_MAX,
    description: 'Competencies to grow, each with a positive gap; saved as draft skills.',
  })
  @Transform(lowercaseEach)
  @IsArray()
  @ArrayMaxSize(PICKS_MAX)
  @ArrayUnique()
  @IsUUID('all', { each: true })
  competencyIds!: string[];

  @ApiProperty({ type: [PlanTrainingItem], maxItems: PLAN_ITEMS_MAX })
  @IsArray()
  @ArrayMaxSize(PLAN_ITEMS_MAX)
  @ValidateNested({ each: true })
  @Type(() => PlanTrainingItem)
  trainingItems!: PlanTrainingItem[];

  @ApiProperty({
    type: String,
    minLength: 1,
    maxLength: ITEM_MAX_LENGTH,
    description: "The agenda item added to the person's next 1:1 (encrypted).",
  })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(ITEM_MAX_LENGTH)
  agendaText!: string;
}

export class PlanResponse {
  @ApiProperty({ type: [SkillResponse] })
  skills!: SkillResponse[];

  @ApiProperty({ type: [TrainingItemResponse] })
  trainingItems!: TrainingItemResponse[];

  @ApiProperty({ type: String, format: 'uuid', description: 'The 1:1 the agenda item went to.' })
  oneOnOneId!: string;

  @ApiProperty({ type: String, format: 'uuid' })
  agendaItemId!: string;
}
