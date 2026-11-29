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

export class CreatedManagerKeyResponse {
  @ApiProperty({
    type: String,
    format: 'byte',
    description:
      'Your recovery private key, base64. Shown only in this response and never stored: ' +
      'save it now, it is the only way to recover your encrypted data.',
  })
  recoveryKey!: string;
}
