import { ApiProperty } from '@nestjs/swagger';
import { Transform } from 'class-transformer';
import { IsNotEmpty, IsString, IsUUID, Matches, MaxLength } from 'class-validator';

import { HAS_LETTER_OR_NUMBER, NO_CONTROL_CHARACTER } from '../people/display-name.js';
import { trim } from '../people/people.dto.js';

/** A team the signed-in manager owns. */
export class TeamResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String, example: 'Platform' })
  name!: string;
}

/** A current member of the team, among the people the signed-in manager manages now. */
export class TeamMemberResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  personId!: string;

  @ApiProperty({ type: String, example: 'Sam Doe' })
  displayName!: string;

  @ApiProperty({ type: String, format: 'date-time' })
  startedAt!: string;
}

export class TeamDetailResponse extends TeamResponse {
  @ApiProperty({
    type: [TeamMemberResponse],
    description:
      'Current members you manage now; someone handed over to another manager is hidden.',
  })
  members!: TeamMemberResponse[];
}

/** Body of create and rename. */
export class TeamNameBody {
  @ApiProperty({ type: String, maxLength: 200, example: 'Platform' })
  @Transform(trim)
  @IsString()
  @IsNotEmpty()
  @MaxLength(200)
  @Matches(NO_CONTROL_CHARACTER, { message: 'name must not contain control or format characters' })
  @Matches(HAS_LETTER_OR_NUMBER, { message: 'name must contain a letter or a number' })
  name!: string;
}

export class AddTeamMemberBody {
  @ApiProperty({ type: String, format: 'uuid', description: 'A person you manage now.' })
  @IsUUID()
  personId!: string;
}
