import { describe, expect, it } from 'vitest';
import { demoData } from '../src/seed.js';

describe('demoData', () => {
  const data = demoData();
  const personIds = new Set([data.manager, ...data.people].map((member) => member.id));

  it('uses only fictitious addresses on the reserved example.com domain', () => {
    for (const member of data.people) {
      expect(member.email).toMatch(/^[a-z]+\.[a-z]+@example\.com$/);
    }
    const emails = data.people.map((member) => member.email.toLowerCase());
    expect(new Set(emails).size).toBe(emails.length);
  });

  it('gives every row a distinct fixed id, so reseeding is a no-op', () => {
    const ids = [
      data.manager,
      ...data.people,
      ...data.teams,
      ...data.memberships,
      ...data.attachments,
    ].map((row) => row.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(demoData()).toEqual(data);
  });

  it('only references seeded people, and nobody manages themselves', () => {
    for (const attachment of data.attachments) {
      expect(personIds.has(attachment.personId)).toBe(true);
      expect(personIds.has(attachment.managerId)).toBe(true);
      expect(attachment.personId).not.toBe(attachment.managerId);
    }
    for (const demoTeam of data.teams) {
      expect(personIds.has(demoTeam.managerPersonId)).toBe(true);
    }
  });

  it('attaches every demo person and team to the local manager, who reports to no one', () => {
    expect(data.manager.email).toBe('manager@localhost');
    const current = data.attachments.filter((attachment) => attachment.endedAt === null);
    expect(current.map((attachment) => attachment.personId).sort()).toEqual(
      data.people.map((member) => member.id).sort(),
    );
    for (const attachment of current) expect(attachment.managerId).toBe(data.manager.id);
    for (const demoTeam of data.teams) expect(demoTeam.managerPersonId).toBe(data.manager.id);
  });

  it('returns fresh dates, so mutating one result cannot alter the next', () => {
    const first = demoData();
    first.attachments[0]?.startedAt.setUTCFullYear(1999);
    expect(demoData().attachments[0]?.startedAt.getUTCFullYear()).toBe(2025);
  });

  it('keeps a manager-change history', () => {
    const closed = data.attachments.filter((attachment) => attachment.endedAt !== null);
    expect(closed.length).toBeGreaterThan(0);
  });
});
