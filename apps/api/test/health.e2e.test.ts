import { readFileSync } from 'node:fs';
import { afterEach, describe, expect, it } from 'vitest';

import { api, blackBox, inProcess, required, type AppUnderTest } from './api-target.js';

import { createApp } from '@/app.factory.js';

let runningApp: AppUnderTest;

/** In URL mode the server under test reports the version of this package, as Nest does. */
const packageVersion = (
  JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8')) as {
    version: string;
  }
).version;

async function startApp(options: Parameters<typeof createApp>[0]) {
  runningApp = await inProcess(() => createApp(options));
  return runningApp;
}

afterEach(async () => {
  await runningApp?.close();
  runningApp = undefined;
});

describe('GET /api/health', () => {
  it('answers 200 with the typed health payload', async () => {
    const app = await startApp({ version: '9.9.9-test' });

    const response = await api(app).get('/api/health');

    expect(response.status).toBe(200);
    expect(response.body.status).toBe('ok');
    expect(response.body.version).toBe(blackBox ? packageVersion : '9.9.9-test');
    expect(response.body.uptimeSeconds).toBeGreaterThanOrEqual(0);
  });

  it.skipIf(blackBox)('has a clean start that can be closed gracefully', async () => {
    const app = required(await startApp({ version: '9.9.9-test' }));
    const response = await api(app).get('/api/health');
    expect(response.status).toBe(200);
    await app.close();
    runningApp = undefined;
  });
});

describe('GET /api/docs-json', () => {
  it('is off by default', async () => {
    const app = await startApp({ version: '9.9.9-test' });

    const response = await api(app).get('/api/docs-json');

    expect(response.status).toBe(404);
  });

  // URL mode: the server under test runs without API_DOCS_ENABLED.
  it.skipIf(blackBox)(
    'serves the OpenAPI document carrying the health path when enabled',
    async () => {
      const app = await startApp({ version: '9.9.9-test', apiDocs: true });

      const response = await api(app).get('/api/docs-json');

      expect(response.status).toBe(200);
      expect(response.body.paths).toHaveProperty('/api/health');
    },
  );
});
