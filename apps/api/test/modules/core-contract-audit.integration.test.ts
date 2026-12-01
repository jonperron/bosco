import { generateMasterKey } from '@bosco/crypto';
import { auditLog, person, type Database } from '@bosco/db';
import { ServiceUnavailableException } from '@nestjs/common';
import { sql } from 'drizzle-orm';
import { afterAll, beforeAll, beforeEach, describe, expect, it } from 'vitest';

import { ManagerKeysService } from '@/crypto/manager-keys.service.js';
import { buildCoreContract, type ModuleJobQueue } from '@/modules/core-contract.js';

import { createMigratedDatabase } from '../auth/throwaway-database.js';

// Every decryption a module asks for leaves one audit row, written by the core: no access without
// a trace, and a trace the module cannot skip.

let db: Database;
let drop: () => Promise<void>;
let managerId: string;
let keys: ManagerKeysService;
// The audit cases never queue work.
const jobs: ModuleJobQueue = { enqueue: async () => undefined };

const contract = () =>
  buildCoreContract({
    module: { name: 'notes', rights: ['crypto'] },
    db,
    keys,
    jobs,
    rights: { canReadArchivedOneOnOne: async () => false },
    managerId: () => managerId,
    currency: 'EUR',
  });

beforeAll(async () => {
  ({ db, drop } = await createMigratedDatabase());
  keys = new ManagerKeysService(db, await generateMasterKey());
  const [row] = await db
    .insert(person)
    .values({ displayName: 'Manager', email: 'manager@example.com' })
    .returning({ id: person.id });
  if (row === undefined) throw new Error('no person inserted');
  managerId = row.id;
  await keys.create(managerId);
});

afterAll(async () => {
  await drop?.();
});

beforeEach(async () => {
  await db.delete(auditLog);
});

describe('core contract decrypt audit', () => {
  it('records the manager, the module and its purpose for each decryption', async () => {
    const sealed = await contract().encrypt('secret', 'note:1');
    expect(await db.select().from(auditLog)).toEqual([]);
    const opened = await contract().decrypt(sealed, 'note:1');
    expect(Buffer.from(opened).toString()).toBe('secret');
    expect(await db.select().from(auditLog)).toEqual([
      {
        id: expect.any(String),
        occurredAt: expect.any(Date),
        actorPersonId: managerId,
        action: 'decrypt',
        subjectPersonId: null,
        module: 'notes',
        purpose: 'note:1',
      },
    ]);
  });

  it('never writes a decrypt entry without the session manager as actor', async () => {
    const sealed = await contract().encrypt('secret', 'note:1');
    const noManager = buildCoreContract({
      module: { name: 'notes', rights: ['crypto'] },
      db,
      keys,
      jobs,
      rights: { canReadArchivedOneOnOne: async () => false },
      managerId: () => {
        throw new Error('no session manager');
      },
      currency: 'EUR',
    });
    await expect(noManager.decrypt(sealed, 'note:1')).rejects.toThrow('no session manager');
    await contract().decrypt(sealed, 'note:1');
    const rows = await db.select().from(auditLog);
    expect(rows.map((row) => row.actorPersonId)).toEqual([managerId]);
  });

  it('records nothing when the decryption itself fails', async () => {
    const sealed = await contract().encrypt('secret', 'note:1');
    await expect(contract().decrypt(sealed, 'note:2')).rejects.toThrow();
    expect(await db.select().from(auditLog)).toEqual([]);
  });

  it('refuses the decryption when the audit row cannot be written', async () => {
    const sealed = await contract().encrypt('secret', 'note:1');
    await db.execute(
      sql`alter table core.audit_log add constraint audit_log_test_refuse check (false) not valid`,
    );
    try {
      // A designed 503, not the driver error: its text could quote the row.
      const refused = contract().decrypt(sealed, 'note:1');
      await expect(refused).rejects.toBeInstanceOf(ServiceUnavailableException);
      await expect(refused).rejects.not.toHaveProperty('cause');
    } finally {
      await db.execute(sql`alter table core.audit_log drop constraint audit_log_test_refuse`);
    }
    expect(await db.select().from(auditLog)).toEqual([]);
  });
});
