export * from './schema.js';
export { createDatabase, type Database } from './client.js';
export {
  appendAuditEntry,
  deleteAuditEntriesBefore,
  type AuditAction,
  type AuditEntry,
} from './audit-log.js';
export { readPersonCoreExport, type PersonCoreExport } from './person-export.js';
export {
  erasePerson,
  findDepartedPeople,
  ErasureRefusedError,
  type ErasureRefusal,
  type PersonErasure,
} from './person-erase.js';
export {
  AccountEmailConflictError,
  AccountPersonLinkedError,
  upsertAccountFromOidc,
  type Account,
  type OidcIdentity,
} from './accounts.js';
export {
  createSession,
  deleteAccountSessions,
  deleteExpiredSessions,
  deleteSession,
  findSession,
  type FoundSession,
} from './sessions.js';
export {
  createManagedPerson,
  findManagedPerson,
  managedSince,
  handOverPerson,
  HandoverRefusedError,
  currentManagerOf,
  isManagedBy,
  isTeamOwner,
  LinkedPersonEmailError,
  listManagedPersons,
  ManagerCycleError,
  PersonEmailConflictError,
  updateManagedPerson,
  wasManagerOf,
  type HandoverRefusal,
  type PersonHandedOver,
  type Person,
} from './access.js';
export { PeopleWritesBusyError, type Transaction } from './people-lock.js';
export {
  addTeamMember,
  createOwnedTeam,
  endTeamMembership,
  findOwnedTeam,
  listMemberTeams,
  listOwnedTeams,
  listVisibleMembers,
  renameOwnedTeam,
  TeamMemberRefusedError,
  type Team,
  type TeamMember,
  type TeamMemberRefusal,
} from './teams.js';
export {
  importManagedPeople,
  NotManagedPeopleError,
  PeopleImportTimeoutError,
  type ManagedImportResult,
  type ManagedPersonInput,
} from './managed-people-import.js';
export {
  findManagerKey,
  findMasterKeyFingerprint,
  finishMasterKeyRotation,
  inManagerKeyTransaction,
  insertManagerKey,
  listManagerKeysAfter,
  MasterKeyBusyError,
  MasterKeyMismatchError,
  replaceWrappedKey,
  switchMasterKey,
  type StoredManagerKey,
  type WrappedManagerKey,
} from './manager-keys.js';
export { migrationsFolder, runMigrations } from './migrate.js';
export { demoData, seedDemoData } from './seed.js';
export { CsvSyntaxError, parseCsv, type CsvRecord } from './csv.js';
export {
  importPeopleCsv,
  parsePeopleCsv,
  PeopleCsvError,
  type PeopleCsvProblem,
  type PeopleCsvRow,
  type PeopleImportResult,
} from './people-import.js';
export {
  assertModuleName,
  createModuleDatabase,
  isModuleName,
  type ModuleDatabase,
  moduleRole,
  isModuleSetUp,
  setUpModules,
  type ModuleRole,
  type ModuleSetup,
} from './modules.js';
