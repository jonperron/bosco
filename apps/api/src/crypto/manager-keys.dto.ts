import { ApiProperty } from '@nestjs/swagger';

export class ManagerKeyStatusResponse {
  @ApiProperty({ type: Boolean, description: 'You have an encryption key.' })
  hasKey!: boolean;

  @ApiProperty({
    type: Boolean,
    description: 'The install has a master key; false: no key can be created.',
  })
  encryptionAvailable!: boolean;
}
