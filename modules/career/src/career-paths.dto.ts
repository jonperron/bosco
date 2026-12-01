import { ApiProperty, ApiPropertyOptional } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import {
  ArrayMaxSize,
  ArrayUnique,
  IsArray,
  IsInt,
  IsNotEmpty,
  IsString,
  IsUUID,
  Max,
  MaxLength,
  Min,
} from 'class-validator';

export const NAME_MAX_LENGTH = 200;
export const HINT_MAX_LENGTH = 500;
export const DESCRIPTION_MAX_LENGTH = 2_000;
/** Bounds what one install, and one path read, can hold. */
export const PATHS_MAX = 200;
export const LEVELS_MAX = 20;
export const COMPETENCIES_MAX = 100;

const trim = ({ value }: { value: unknown }): unknown =>
  typeof value === 'string' ? value.trim() : value;

/** Who last changed it, as a core manager id (null once that manager was erased), and when. */
class TracedResponse {
  @ApiProperty({ type: String, format: 'uuid', nullable: true })
  editedBy!: string | null;

  @ApiProperty({ type: String, format: 'date-time' })
  editedAt!: string;
}

export class CareerLevelResponse extends TracedResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  name!: string;
}

export class CareerCompetencyResponse extends TracedResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  name!: string;

  @ApiProperty({ type: String })
  hint!: string;
}

export class CareerCellResponse extends TracedResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  levelId!: string;

  @ApiProperty({ type: String, format: 'uuid' })
  competencyId!: string;

  @ApiProperty({ type: Number, minimum: 1, maximum: 5 })
  expectedLevel!: number;

  @ApiProperty({ type: String })
  description!: string;
}

export class CareerPathSummaryResponse extends TracedResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  name!: string;

  @ApiProperty({ type: Number })
  levelCount!: number;
}

/** A path and its matrix; the path's trace names the last change anywhere in it. */
export class CareerPathResponse extends TracedResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String })
  name!: string;

  @ApiProperty({ type: [CareerLevelResponse], description: 'In order, lowest first.' })
  levels!: CareerLevelResponse[];

  @ApiProperty({ type: [CareerCompetencyResponse], description: 'In order.' })
  competencies!: CareerCompetencyResponse[];

  @ApiProperty({ type: [CareerCellResponse], description: 'The cells filled in so far.' })
  cells!: CareerCellResponse[];
}

export class NameBody {
  @ApiProperty({ type: String, minLength: 1, maxLength: NAME_MAX_LENGTH })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(NAME_MAX_LENGTH)
  name!: string;
}

export class CompetencyBody extends NameBody {
  @ApiPropertyOptional({ type: String, maxLength: HINT_MAX_LENGTH, description: 'Default empty.' })
  @Transform(trim)
  @IsString()
  @MaxLength(HINT_MAX_LENGTH)
  hint: string = '';
}

export class ReorderLevelsBody {
  @ApiProperty({
    type: [String],
    format: 'uuid',
    maxItems: LEVELS_MAX,
    description: 'Every level id of the path, once each, in the new order.',
  })
  @IsArray()
  @ArrayMaxSize(LEVELS_MAX)
  @ArrayUnique()
  @IsUUID('all', { each: true })
  levelIds!: string[];
}

export class ReorderCompetenciesBody {
  @ApiProperty({
    type: [String],
    format: 'uuid',
    maxItems: COMPETENCIES_MAX,
    description: 'Every competency id of the path, once each, in the new order.',
  })
  @IsArray()
  @ArrayMaxSize(COMPETENCIES_MAX)
  @ArrayUnique()
  @IsUUID('all', { each: true })
  competencyIds!: string[];
}

export class CellBody {
  @ApiProperty({
    type: Number,
    minimum: 1,
    maximum: 5,
    description: '1 learning, 5 sets the standard.',
  })
  @IsInt()
  @Min(1)
  @Max(5)
  expectedLevel!: number;

  @ApiProperty({ type: String, maxLength: DESCRIPTION_MAX_LENGTH })
  @Transform(trim)
  @IsString()
  @MaxLength(DESCRIPTION_MAX_LENGTH)
  description!: string;
}
