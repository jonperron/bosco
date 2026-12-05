import { readFileSync } from 'node:fs';
import { isDeepStrictEqual } from 'node:util';

import { describe, expect, it } from 'vitest';

import { createApp } from '@/app.factory.js';
import { REGISTERED_MODULES } from '@/modules/registry.js';
import { buildOpenapiDocument } from '@/openapi.js';

type Document = Readonly<Record<string, unknown>>;

const committed = JSON.parse(
  readFileSync(new URL('../openapi.json', import.meta.url), 'utf8'),
) as Document;

function record(value: unknown): Readonly<Record<string, unknown>> {
  return value !== null && typeof value === 'object' ? (value as Record<string, unknown>) : {};
}

function omit(value: unknown, ...keys: string[]): Readonly<Record<string, unknown>> {
  return Object.fromEntries(Object.entries(record(value)).filter(([key]) => !keys.includes(key)));
}

/**
 * Where Nest's document is not part of the committed (Rust) one: every Nest path and schema must
 * be there, identical; paths and schemas only Rust serves are allowed. `openapi` is skipped:
 * Nest's swagger emits 3.0.0, the Rust document 3.1.0.
 */
function nestDrift(nest: Document, rust: Document): string[] {
  const subset = (pointer: string, left: unknown, right: unknown) =>
    Object.entries(record(left))
      .filter(([key, value]) => !isDeepStrictEqual(value, record(right)[key]))
      .map(([key]) => `${pointer}/${key}`);
  const nestComponents = record(nest['components']);
  const rustComponents = record(rust['components']);
  return [
    ...subset('/paths', nest['paths'], rust['paths']),
    ...subset('/components/schemas', nestComponents['schemas'], rustComponents['schemas']),
    ...subset('/components', omit(nestComponents, 'schemas'), rustComponents),
    ...subset('', omit(nest, 'openapi', 'paths', 'components'), rust),
  ];
}

describe('nestDrift', () => {
  const nest = {
    openapi: '3.0.0',
    info: { title: 'Bosco API' },
    paths: { '/api/a': { get: { summary: 'a' } } },
    components: { schemas: { A: { type: 'string' } }, securitySchemes: { cookie: {} } },
  };
  const rust = {
    ...nest,
    openapi: '3.1.0',
    paths: { ...nest.paths, '/api/rust-only': { get: {} } },
    components: { ...nest.components, schemas: { ...nest.components.schemas, R: {} } },
  };

  it('accepts paths and schemas only Rust serves, and the version line', () => {
    expect(nestDrift(nest, rust)).toEqual([]);
  });

  it('names every Nest path, schema or field the Rust document lacks or changes', () => {
    const drifted = {
      ...rust,
      info: { title: 'Other' },
      paths: { '/api/a': { get: { summary: 'changed' } } },
      components: { schemas: {}, securitySchemes: {} },
    };
    expect(nestDrift(nest, drifted)).toEqual([
      '/paths//api/a',
      '/components/schemas/A',
      '/components/securitySchemes',
      '/info',
    ]);
  });
});

describe('committed OpenAPI contract (generated from the Rust API)', () => {
  it('holds every route and schema Nest still serves, identical', async () => {
    const enabledModules = REGISTERED_MODULES.map((module) => module.name);
    const app = await createApp({ apiDocs: true, enabledModules });
    try {
      // Through JSON, as a written contract: swagger leaves undefined fields (x-enumNames) in.
      const nest = JSON.parse(JSON.stringify(buildOpenapiDocument(app))) as Document;
      expect(nestDrift(nest, committed)).toEqual([]);
    } finally {
      await app.close();
    }
  });
});
