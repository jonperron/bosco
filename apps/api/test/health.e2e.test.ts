import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

import { api } from './api-target.js';

/** The server under test reports the version of this package. */
const packageVersion = (
  JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8')) as {
    version: string;
  }
).version;

describe('GET /api/health', () => {
  it('answers 200 with the typed health payload', async () => {
    const response = await api().get('/api/health');

    expect(response.status).toBe(200);
    expect(response.body.status).toBe('ok');
    expect(response.body.version).toBe(packageVersion);
    expect(response.body.uptimeSeconds).toBeGreaterThanOrEqual(0);
  });
});

describe('GET /api/docs-json', () => {
  it('is off by default', async () => {
    const response = await api().get('/api/docs-json');

    expect(response.status).toBe(404);
  });
});
