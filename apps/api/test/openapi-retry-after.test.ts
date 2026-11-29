import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

interface Operation {
  readonly security?: readonly unknown[];
  readonly responses: Readonly<Record<string, { readonly headers?: Record<string, unknown> }>>;
}

const document = JSON.parse(readFileSync(new URL('../openapi.json', import.meta.url), 'utf8')) as {
  readonly paths: Readonly<Record<string, Readonly<Record<string, Operation>>>>;
};

const operations = Object.entries(document.paths).flatMap(([path, methods]) =>
  Object.entries(methods).map(([method, operation]) => ({ path, method, operation })),
);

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
    const writes = operations.filter(
      ({ method, operation }) =>
        !['get', 'head', 'options'].includes(method) && (operation.security?.length ?? 0) > 0,
    );
    const missing = writes
      .filter(({ operation }) => operation.responses['429'] === undefined)
      .map(({ path, method }) => `${method} ${path}`);
    expect(writes.map(({ path }) => path)).toContain('/api/auth/logout-everywhere');
    expect(missing).toEqual([]);
  });
});
