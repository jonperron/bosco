import { ApiProperty } from '@nestjs/swagger';
import { IsNotEmpty, IsString, MaxLength } from 'class-validator';

export const NOTE_MAX_LENGTH = 10_000;

export class CreateNoteBody {
  @ApiProperty({ type: String, maxLength: NOTE_MAX_LENGTH, description: 'The note, in clear.' })
  @IsString()
  @IsNotEmpty()
  @MaxLength(NOTE_MAX_LENGTH)
  text!: string;
}

export class NoteResponse {
  @ApiProperty({ type: String, format: 'uuid' })
  id!: string;

  @ApiProperty({ type: String, description: 'Decrypted for you; stored encrypted.' })
  text!: string;

  @ApiProperty({ type: String, format: 'date-time' })
  createdAt!: string;

  @ApiProperty({
    type: Boolean,
    description: 'Written before the person changed manager: read-only.',
  })
  archived!: boolean;

  @ApiProperty({
    type: Boolean,
    description: 'You wrote it; false: a previous manager did (ONE_ON_ONE_SHARING).',
  })
  mine!: boolean;
}
