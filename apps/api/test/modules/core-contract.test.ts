import type { Database } from '@bosco/db';
import { NotImplementedException } from '@nestjs/common';
import { describe, expect, it } from 'vitest';

import { buildCoreContract } from '@/modules/core-contract.js';
import { UnwiredManagerKeys, type ManagerKeys } from '@/modules/manager-keys.js';

// The database is never reached in these cases: each one stops before the first query.
const NO_DATABASE = {} as Database;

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
      managerId: () => 'manager-1',
    });
    await expect(contract.people.list()).rejects.toThrow(/did not declare the right "people:read"/);
    await expect(contract.people.find('x')).rejects.toThrow(/people:read/);
    await expect(contract.encrypt('secret', 'note:1')).rejects.toThrow(/"crypto"/);
    await expect(contract.decrypt(new Uint8Array(), 'note:1')).rejects.toThrow(/"crypto"/);
  });

  it('encrypts for the request manager, under a purpose bound to the module', async () => {
    const calls: unknown[][] = [];
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db: NO_DATABASE,
      keys: recordingKeys(calls),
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

  it('answers null for a person id that is not a uuid, without a query', async () => {
    const contract = buildCoreContract({
      module: { name: 'notes', rights: ['people:read'] },
      db: NO_DATABASE,
      keys: recordingKeys([]),
      managerId: () => 'manager-1',
    });
    await expect(contract.people.find('1 or 1=1')).resolves.toBeNull();
  });
});

describe('UnwiredManagerKeys', () => {
  it('answers 501 until the manager-key service is bound', async () => {
    const keys = new UnwiredManagerKeys();
    await expect(keys.encryptFor()).rejects.toBeInstanceOf(NotImplementedException);
    await expect(keys.decryptFor()).rejects.toBeInstanceOf(NotImplementedException);
  });
});
