import { describe, expect, it } from 'vitest';

import { pickBackend } from '../e2e/mixed-proxy';

describe('mixed-running proxy routing', () => {
  it.each([
    ['GET', '/', 'rust'],
    ['GET', '/people/1?tab=notes', 'rust'],
    ['GET', '/assets/index.js', 'rust'],
    ['GET', '/apiary', 'rust'],
    ['GET', '/api/health', 'rust'],
    ['GET', '/API/Health/', 'rust'],
    ['GET', '/api/auth/me', 'rust'],
    ['POST', '/api/auth/logout-everywhere', 'rust'],
    ['POST', '/api/manager-key', 'rust'],
    ['GET', '/api/people?status=active', 'rust'],
    ['POST', '/api/people/import', 'rust'],
    ['PATCH', '/api/people/42', 'rust'],
    ['GET', '/api/people/42/export', 'rust'],
    ['POST', '/api/people/42/handover', 'rust'],
    ['DELETE', '/api/teams/1/members/2', 'rust'],
    ['DELETE', '/api/people/42', 'rust'],
    ['DELETE', '/api/people/42/', 'rust'],
    ['GET', '/api/people/42/one-on-ones', 'nest'],
    ['GET', '/api/modules', 'rust'],
    ['GET', '/API/Modules/', 'rust'],
    ['GET', '/api/modules/example-notes/people/1/notes', 'rust'],
    ['POST', '/API/Modules/Example-Notes/people/1/notes/', 'rust'],
    ['GET', '/api/modules/career/people/1/one-on-ones', 'rust'],
    ['PUT', '/API/Modules/Career/teams/1/budgets/2026/', 'rust'],
    // Every module path: a module not compiled in answers 404 on Rust, as it did on Nest.
    ['GET', '/api/modules/fixture/items', 'rust'],
    ['GET', '/api/modulesx', 'nest'],
    ['GET', '/api/docs-json', 'nest'],
    ['GET', '/api', 'nest'],
    ['GET', '/api/unknown', 'nest'],
  ])('%s %s goes to %s', (method, url, backend) => {
    expect(pickBackend(method, url)).toBe(backend);
  });
});
