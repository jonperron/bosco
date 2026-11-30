import { ApiProperty } from '@nestjs/swagger';

// The OpenAPI shape of a GDPR export; @bosco/db's PersonCoreExport is the source of the rows.

const UUID = { type: String, format: 'uuid' } as const;
const DATE = { type: String, format: 'date-time' } as const;
const NULLABLE_DATE = { ...DATE, nullable: true } as const;
const NULLABLE_TEXT = { type: String, nullable: true } as const;

export class ExportedPerson {
  @ApiProperty(UUID) id!: string;
  @ApiProperty({ type: String }) displayName!: string;
  @ApiProperty({ type: String }) email!: string;
  @ApiProperty(DATE) createdAt!: Date;
  @ApiProperty(DATE) updatedAt!: Date;
}

/** The person's login account: no OIDC subject, no session, no key. */
export class ExportedAccount {
  @ApiProperty(UUID) id!: string;
  @ApiProperty({ type: String }) email!: string;
  @ApiProperty({ type: String }) displayName!: string;
  @ApiProperty(DATE) createdAt!: Date;
  @ApiProperty(DATE) updatedAt!: Date;
}

export class ExportedAttachment {
  @ApiProperty(UUID) managerId!: string;
  @ApiProperty(DATE) startedAt!: Date;
  @ApiProperty(NULLABLE_DATE) endedAt!: Date | null;
}

export class ExportedMembership {
  @ApiProperty(UUID) teamId!: string;
  @ApiProperty({ ...NULLABLE_TEXT, description: 'Null unless you own the team.' })
  teamName!: string | null;
  @ApiProperty(DATE) startedAt!: Date;
  @ApiProperty(NULLABLE_DATE) endedAt!: Date | null;
}

export class ExportedTeam {
  @ApiProperty(UUID) id!: string;
  @ApiProperty({ type: String }) name!: string;
  @ApiProperty(DATE) createdAt!: Date;
}

export class ExportedAuditEntry {
  @ApiProperty(DATE) occurredAt!: Date;
  @ApiProperty({ type: String }) action!: string;
  @ApiProperty({ ...UUID, nullable: true }) actorPersonId!: string | null;
  @ApiProperty({ ...UUID, nullable: true }) subjectPersonId!: string | null;
  @ApiProperty(NULLABLE_TEXT) module!: string | null;
  @ApiProperty(NULLABLE_TEXT) purpose!: string | null;
}

/** Everything about one person that the exporting manager can read in clear. */
export class PersonExportResponse {
  @ApiProperty(DATE) exportedAt!: Date;
  @ApiProperty({ type: ExportedPerson }) person!: ExportedPerson;
  @ApiProperty({ type: ExportedAccount, nullable: true }) account!: ExportedAccount | null;
  @ApiProperty({ type: [ExportedAttachment] }) managerAttachments!: ExportedAttachment[];
  @ApiProperty({ type: [ExportedMembership] }) teamMemberships!: ExportedMembership[];
  @ApiProperty({ type: [ExportedTeam], description: 'Filled only when you export yourself.' })
  ownedTeams!: ExportedTeam[];
  @ApiProperty({
    type: [ExportedAuditEntry],
    description: 'Entries about the person; by them too when you export yourself.',
  })
  auditEntries!: ExportedAuditEntry[];
  @ApiProperty({
    type: 'object',
    additionalProperties: true,
    description: 'What each enabled module returns, by module name.',
  })
  modules!: Record<string, unknown>;
}
