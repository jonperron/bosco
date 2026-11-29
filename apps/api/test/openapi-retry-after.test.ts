import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

interface Operation {
  readonly responses: Readonly<Record<string, { readonly headers?: Record<string, unknown> }>>;
}

const document = JSON.parse(readFileSync(new URL('../openapi.json', import.meta.url), 'utf8')) as {
  readonly paths: Readonly<Record<string, Readonly<Record<string, Operation>>>>;
};

const operations = Object.entries(document.paths).flatMap(([path, methods]) =>
  Object.entries(methods).map(([method, operation]) => ({ path, method, operation })),
);

// Writes SessionGuard does not run on, so its write limit never answers 429 there. Listed by
// hand: OpenAPI security metadata is a separate decorator and cannot prove the guard runs.
const WRITES_WITHOUT_SESSION_GUARD = ['post /api/auth/logout'];

describe('committed OpenAPI document', () => {
  it('declares Retry-After on every 429 and 503 answer', () => {
    const missing = operations.flatMap(({ path, method, operation }) =>
      ['429', '503']
        .filter((status) => operation.responses[status] !== undefined)
        .filter((status) => operation.responses[status]?.headers?.['Retry-After'] === undefined)
        .map((status) => `${method} ${path} ${status}`),
    );
    expect(missing).toEqual([]);
  });

  it('declares the 429 of the write limit on every write behind the session guard', () => {
    const writes = operations
      .filter(({ method }) => !['get', 'head', 'options'].includes(method))
      .filter(({ path, method }) => !WRITES_WITHOUT_SESSION_GUARD.includes(`${method} ${path}`));
    const missing = writes
      .filter(({ operation }) => operation.responses['429'] === undefined)
      .map(({ path, method }) => `${method} ${path}`);
    expect(writes.map(({ path }) => path)).toContain('/api/auth/logout-everywhere');
    expect(missing).toEqual([]);
  });
});
