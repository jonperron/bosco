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

  it('declares the 429 of the write limit on logout-everywhere', () => {
    const logout = document.paths['/api/auth/logout-everywhere']?.['post'];
    expect(logout?.responses['429']).toBeDefined();
  });
});
