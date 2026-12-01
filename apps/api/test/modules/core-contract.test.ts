import { CiphertextNotOpenedError } from '@bosco/crypto';
import type { Database } from '@bosco/db';
import {
  EncryptionNotConfiguredError,
  MAX_PURPOSE_LENGTH,
  NoManagerKeyError,
  NotDecryptableError,
  PurposeTooLongError,
} from '@bosco/module-sdk';
import { ConflictException, NotImplementedException } from '@nestjs/common';
import { describe, expect, it } from 'vitest';

import {
  buildCoreContract,
  type ManagerKeys,
  type ModuleJobQueue,
} from '@/modules/core-contract.js';

// The database is never reached in these cases: each one stops before the first query.
const NO_DATABASE = {} as Database;
// Only the audit insert reaches it; the audit itself is covered by the integration suite.
const AUDIT_ONLY = { insert: () => ({ values: async () => undefined }) } as unknown as Database;

function recordingJobs(calls: unknown[][]): ModuleJobQueue {
  return {
    enqueue: async (...args) => {
      calls.push(args);
    },
  };
}

/** Lets no one read another manager's archived note. */
const NO_SHARING = { canReadArchivedOneOnOne: async () => false };

function recordingKeys(calls: unknown[][]): ManagerKeys {
  return {
    encryptFor: async (...args) => {
      calls.push(['encrypt', ...args]);
      return new Uint8Array([1]);
    },
    decryptFor: async (...args) => {
      calls.push(['decrypt', ...args]);
      return new Uint8Array([2]);
    },
  };
}

describe('buildCoreContract', () => {
  it('refuses a call whose right the manifest did not declare', async () => {
    const contract = buildCoreContract({
      module: { name: 'quiet', rights: [] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });
    await expect(contract.people.list()).rejects.toThrow(/did not declare the right "people:read"/);
    await expect(contract.people.find('x')).rejects.toThrow(/people:read/);
    await expect(contract.teams.list()).rejects.toThrow(/people:read/);
    await expect(contract.teams.ofPerson('x')).rejects.toThrow(/people:read/);
    await expect(contract.encrypt('secret', 'note:1')).rejects.toThrow(/"crypto"/);
    await expect(contract.decrypt(new Uint8Array(), 'note:1')).rejects.toThrow(/"crypto"/);
    await expect(contract.jobs.enqueue('sweep')).rejects.toThrow(/"jobs"/);
    await expect(
      contract.oneOnOne.decrypt({
        personId: PERSON,
        authorManagerId: AUTHOR,
        ciphertext: new Uint8Array(),
        purpose: 'note:1',
      }),
    ).rejects.toThrow(/"crypto"/);
    await expect(
      contract.oneOnOne.encrypt({ personId: PERSON, plaintext: 'x', purpose: 'note:1' }),
    ).rejects.toThrow(/"crypto"/);
  });

  it('queues a job for the contract manager, under the module name', async () => {
    const calls: unknown[][] = [];
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['jobs'] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs(calls),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });
    await contract.jobs.enqueue('sweep', { managerId: 'manager-2' });
    await contract.jobs.enqueue('sweep');
    expect(calls).toEqual([
      ['notes', 'manager-1', 'sweep', { managerId: 'manager-2' }],
      ['notes', 'manager-1', 'sweep', {}],
    ]);
  });

  it('encrypts for the request manager, under a purpose bound to the module', async () => {
    const calls: unknown[][] = [];
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: AUDIT_ONLY,
      keys: recordingKeys(calls),
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });
    await contract.encrypt('secret', 'note:1');
    const sealed = new Uint8Array([9]);
    await contract.decrypt(sealed, 'note:1');
    expect(calls).toEqual([
      ['encrypt', 'manager-1', 'secret', 'module:notes:note:1'],
      ['decrypt', 'manager-1', sealed, 'module:notes:note:1'],
    ]);
    await expect(contract.encrypt('secret', ' ')).rejects.toThrow(/purpose is required/);
    // A 1:1 note is sealed only through oneOnOne, behind its rights checks.
    const forged = `one-on-one:00000000-0000-4000-8000-000000000001:note:1`;
    await expect(contract.encrypt('secret', forged)).rejects.toThrow(/reserved/);
    await expect(contract.decrypt(sealed, forged)).rejects.toThrow(/reserved/);
    expect(calls).toHaveLength(2);
  });

  it('caps the purpose length before any key call, for encrypt and decrypt', async () => {
    const calls: unknown[][] = [];
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: AUDIT_ONLY,
      keys: recordingKeys(calls),
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });
    const atLimit = 'n'.repeat(MAX_PURPOSE_LENGTH);
    const overLimit = 'n'.repeat(MAX_PURPOSE_LENGTH + 1);
    const sealed = new Uint8Array([9]);
    await contract.encrypt('secret', atLimit);
    await contract.decrypt(sealed, atLimit);
    await contract.encrypt('secret', 'note:3f1c2a4e-8b7d-4c6a-9e5f-0a1b2c3d4e5f');
    await contract.decrypt(sealed, 'note:3f1c2a4e-8b7d-4c6a-9e5f-0a1b2c3d4e5f');
    await expect(contract.encrypt('secret', overLimit)).rejects.toBeInstanceOf(PurposeTooLongError);
    await expect(contract.decrypt(sealed, overLimit)).rejects.toBeInstanceOf(PurposeTooLongError);
    expect(calls.map((call) => call[3])).toEqual([
      `module:notes:${atLimit}`,
      `module:notes:${atLimit}`,
      'module:notes:note:3f1c2a4e-8b7d-4c6a-9e5f-0a1b2c3d4e5f',
      'module:notes:note:3f1c2a4e-8b7d-4c6a-9e5f-0a1b2c3d4e5f',
    ]);
  });

  it('names the manager it answers for, without any right', () => {
    const contract = buildCoreContract({
      module: { name: 'quiet', rights: [] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });
    expect(contract.managerId()).toBe('manager-1');
  });

  it('answers null for a person id that is not a uuid, without a query', async () => {
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['people:read'] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });
    await expect(contract.people.find('1 or 1=1')).resolves.toBeNull();
    expect(contract.currency()).toBe('EUR');
    await expect(contract.teams.ofPerson('1 or 1=1')).resolves.toEqual([]);
  });
});

const PERSON = '00000000-0000-4000-8000-000000000001';
const AUTHOR = '00000000-0000-4000-8000-000000000002';
const READER = '00000000-0000-4000-8000-000000000003';

describe('core contract archived 1:1 notes', () => {
  const contractWith = (calls: unknown[][], allowed: boolean) =>
    buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: AUDIT_ONLY,
      keys: recordingKeys(calls),
      jobs: recordingJobs([]),
      rights: {
        canReadArchivedOneOnOne: async (note) => {
          calls.push(['rights', note]);
          return allowed;
        },
      },
      managerId: () => READER,
      currency: 'EUR',
    });
  const note = { personId: PERSON, authorManagerId: AUTHOR, purpose: 'note:1' };

  it('opens the note with the author key once the core allows the contract manager', async () => {
    const calls: unknown[][] = [];
    const sealed = new Uint8Array([7]);
    await expect(
      contractWith(calls, true).oneOnOne.decrypt({ ...note, ciphertext: sealed }),
    ).resolves.toEqual(new Uint8Array([2]));
    expect(calls).toEqual([
      ['rights', { readerId: READER, authorId: AUTHOR, personId: PERSON }],
      ['decrypt', AUTHOR, sealed, `module:notes:one-on-one:${PERSON}:note:1`],
    ]);
  });

  it('answers null without touching a key when the core refuses', async () => {
    const calls: unknown[][] = [];
    const refused = contractWith(calls, false).oneOnOne.decrypt({
      ...note,
      ciphertext: new Uint8Array([7]),
    });
    await expect(refused).resolves.toBeNull();
    expect(calls).toEqual([['rights', { readerId: READER, authorId: AUTHOR, personId: PERSON }]]);
  });

  it('answers null for ids that are not uuids, without a query', async () => {
    const calls: unknown[][] = [];
    const contract = contractWith(calls, true);
    const ciphertext = new Uint8Array([7]);
    await expect(
      contract.oneOnOne.decrypt({ ...note, ciphertext, personId: 'x' }),
    ).resolves.toBeNull();
    await expect(
      contract.oneOnOne.decrypt({ ...note, ciphertext, authorManagerId: 'x' }),
    ).resolves.toBeNull();
    await expect(
      contract.oneOnOne.encrypt({ personId: 'x', plaintext: 'x', purpose: 'note:1' }),
    ).resolves.toBeNull();
    await expect(
      contract.oneOnOne.canRead({ personId: PERSON, authorManagerId: 'x' }),
    ).resolves.toBe(false);
    expect(calls).toEqual([]);
  });

  it.each([true, false])('tells whether the manager may read an author notes: %s', async (ok) => {
    const calls: unknown[][] = [];
    await expect(
      contractWith(calls, ok).oneOnOne.canRead({ personId: PERSON, authorManagerId: AUTHOR }),
    ).resolves.toBe(ok);
    // No key touched, nothing opened: nothing to audit.
    expect(calls).toEqual([['rights', { readerId: READER, authorId: AUTHOR, personId: PERSON }]]);
  });

  it('needs the crypto right to ask', async () => {
    const contract = buildCoreContract({
      module: { name: 'quiet', rights: [] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => READER,
      currency: 'EUR',
    });
    await expect(
      contract.oneOnOne.canRead({ personId: PERSON, authorManagerId: AUTHOR }),
    ).rejects.toThrow(/"crypto"/);
  });

  it('answers NotDecryptableError for a note that does not open (moved or tampered)', async () => {
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: AUDIT_ONLY,
      keys: {
        encryptFor: async () => new Uint8Array([1]),
        decryptFor: () => Promise.reject(new CiphertextNotOpenedError()),
      },
      jobs: recordingJobs([]),
      rights: { canReadArchivedOneOnOne: async () => true },
      managerId: () => READER,
      currency: 'EUR',
    });
    await expect(
      contract.oneOnOne.decrypt({ ...note, ciphertext: new Uint8Array([7]) }),
    ).rejects.toBeInstanceOf(NotDecryptableError);
  });
});

describe('core contract encryption errors', () => {
  const failingWith = (error: Error): ManagerKeys => ({
    encryptFor: () => Promise.reject(error),
    decryptFor: () => Promise.reject(error),
  });
  const contractWith = (keys: ManagerKeys) =>
    buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: NO_DATABASE,
      keys,
      jobs: recordingJobs([]),
      rights: NO_SHARING,
      managerId: () => 'manager-1',
      currency: 'EUR',
    });

  it('turns the key service HTTP answers into typed errors a module can handle', async () => {
    const unconfigured = contractWith(failingWith(new NotImplementedException()));
    await expect(unconfigured.encrypt('x', 'note:1')).rejects.toBeInstanceOf(
      EncryptionNotConfiguredError,
    );
    const noKey = contractWith(failingWith(new ConflictException()));
    await expect(noKey.decrypt(new Uint8Array(), 'note:1')).rejects.toBeInstanceOf(
      NoManagerKeyError,
    );
    const other = new Error('tampered');
    await expect(contractWith(failingWith(other)).decrypt(new Uint8Array(), 'n')).rejects.toBe(
      other,
    );
  });
});
