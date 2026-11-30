import type { Database } from '@bosco/db';
import {
  EncryptionNotConfiguredError,
  MAX_PURPOSE_LENGTH,
  NoManagerKeyError,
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

function recordingJobs(calls: unknown[][]): ModuleJobQueue {
  return {
    enqueue: async (...args) => {
      calls.push(args);
    },
  };
}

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
      managerId: () => 'manager-1',
    });
    await expect(contract.people.list()).rejects.toThrow(/did not declare the right "people:read"/);
    await expect(contract.people.find('x')).rejects.toThrow(/people:read/);
    await expect(contract.encrypt('secret', 'note:1')).rejects.toThrow(/"crypto"/);
    await expect(contract.decrypt(new Uint8Array(), 'note:1')).rejects.toThrow(/"crypto"/);
    await expect(contract.jobs.enqueue('sweep')).rejects.toThrow(/"jobs"/);
  });

  it('queues a job for the contract manager, under the module name', async () => {
    const calls: unknown[][] = [];
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['jobs'] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs(calls),
      managerId: () => 'manager-1',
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
    // Only the audit insert reaches it; the audit itself is covered by the integration suite.
    const auditOnly = { insert: () => ({ values: async () => undefined }) } as unknown as Database;
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: auditOnly,
      keys: recordingKeys(calls),
      jobs: recordingJobs([]),
      managerId: () => 'manager-1',
    });
    await contract.encrypt('secret', 'note:1');
    const sealed = new Uint8Array([9]);
    await contract.decrypt(sealed, 'note:1');
    expect(calls).toEqual([
      ['encrypt', 'manager-1', 'secret', 'module:notes:note:1'],
      ['decrypt', 'manager-1', sealed, 'module:notes:note:1'],
    ]);
    await expect(contract.encrypt('secret', ' ')).rejects.toThrow(/purpose is required/);
  });

  it('caps the purpose length before any key call, for encrypt and decrypt', async () => {
    const calls: unknown[][] = [];
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: NO_DATABASE,
      keys: recordingKeys(calls),
      jobs: recordingJobs([]),
      managerId: () => 'manager-1',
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

  it('answers null for a person id that is not a uuid, without a query', async () => {
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['people:read'] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      jobs: recordingJobs([]),
      managerId: () => 'manager-1',
    });
    await expect(contract.people.find('1 or 1=1')).resolves.toBeNull();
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
      managerId: () => 'manager-1',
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
