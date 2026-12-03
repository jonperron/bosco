import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { tmpdir } from 'node:os';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import {
  api,
  BLACKBOX_WEB_DIST,
  blackBox,
  inProcess,
  servesWebDist,
  type AppUnderTest,
} from './api-target.js';

import { createApp } from '@/app.factory.js';

let runningApp: AppUnderTest;
let webDist: string;

beforeEach(() => {
  // URL mode: the files go into the directory the server under test already serves.
  webDist = BLACKBOX_WEB_DIST ?? mkdtempSync(path.join(tmpdir(), 'bosco-web-dist-'));
  writeFileSync(
    path.join(webDist, 'index.html'),
    '<!doctype html><html><head><title>Bosco</title></head><body><div id="root"></div></body></html>',
  );
});

afterEach(async () => {
  await runningApp?.close();
  runningApp = undefined;
  if (webDist !== BLACKBOX_WEB_DIST) rmSync(webDist, { recursive: true, force: true });
});

describe('security headers', () => {
  const pathNames = servesWebDist ? ['/api/health', '/'] : ['/api/health'];
  it.each(pathNames)('are sent on %s, without x-powered-by', async (pathName) => {
    runningApp = await inProcess(() => createApp({ webDist, version: '9.9.9-test' }));

    const response = await api(runningApp).get(pathName);

    expect(response.status).toBe(200);
    expect(response.headers).not.toHaveProperty('x-powered-by');
    expect(response.headers['content-security-policy']).toContain("script-src 'self'");
    expect(response.headers['x-content-type-options']).toBe('nosniff');
    expect(response.headers['strict-transport-security']).toBe('max-age=31536000');
    // Self-hosted installs may serve plain HTTP on a LAN address, where this
    // directive would upgrade the SPA's own scripts to an https URL that fails.
    expect(response.headers['content-security-policy']).not.toContain('upgrade-insecure-requests');
  });

  // URL mode: the server under test runs without API_DOCS_ENABLED.
  it.skipIf(blackBox)(
    'keep the Swagger UI on same-origin scripts when the docs are enabled',
    async () => {
      runningApp = await inProcess(() => createApp({ version: '9.9.9-test', apiDocs: true }));

      const response = await api(runningApp).get('/api/docs');

      expect(response.status).toBe(200);
      expect(response.headers['content-security-policy']).toContain("script-src 'self'");
      // Every script of the page is an external same-origin file, so the CSP lets it run.
      const scriptTags = response.text.match(/<script\b[^>]*>/g) ?? [];
      expect(scriptTags.length).toBeGreaterThan(0);
      for (const tag of scriptTags) {
        // A src without a scheme or a leading // stays on the page's origin.
        expect(tag).toMatch(/\ssrc=["'](?![a-z][a-z0-9+.-]*:|\/\/)[^"']+["']/i);
      }
      expect(response.text).toMatch(/<script src="[^"]*swagger-ui-init\.js">/);
    },
  );
});
