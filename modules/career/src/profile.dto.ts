import { ApiProperty } from '@nestjs/swagger';

export const HISTORY_KINDS = ['objective_done'] as const;
export type HistoryKind = (typeof HISTORY_KINDS)[number];

/** How many records the module keeps about the person; each one is listed by its own route. */
export class ProfileCountsResponse {
  @ApiProperty({ type: Number, description: 'The 1:1s you can read, as the 1:1s list shows.' })
  oneOnOnes!: number;

  @ApiProperty({ type: Number, description: 'Objectives of every year.' })
  objectives!: number;

  @ApiProperty({ type: Number, description: 'Training items of every year, drafts included.' })
  trainingItems!: number;
}

export class HistoryLineResponse {
  @ApiProperty({ type: String, enum: HISTORY_KINDS })
  kind!: HistoryKind;

  @ApiProperty({ type: String, format: 'date', description: 'The day it happened.' })
  on!: string;

  @ApiProperty({ type: String, description: 'The objective title.' })
  title!: string;

  @ApiProperty({ type: Number, description: 'The objective year.' })
  year!: number;
}

export class CareerProfileResponse {
  @ApiProperty({ type: ProfileCountsResponse })
  counts!: ProfileCountsResponse;

  @ApiProperty({
    type: [HistoryLineResponse],
    description: 'Newest first, at most the 50 newest lines.',
  })
  history!: HistoryLineResponse[];
}
