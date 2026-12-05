import { writeFileSync } from 'node:fs';
import path from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';

import { api, BLACKBOX_WEB_DIST } from './api-target.js';

beforeEach(() => {
  // The files go into the directory the server under test already serves.
  if (BLACKBOX_WEB_DIST === undefined) return;
  writeFileSync(
    path.join(BLACKBOX_WEB_DIST, 'index.html'),
    '<!doctype html><html><head><title>Bosco</title></head><body><div id="root"></div></body></html>',
  );
});

describe('security headers', () => {
  const pathNames = BLACKBOX_WEB_DIST === undefined ? ['/api/health'] : ['/api/health', '/'];
  it.each(pathNames)('are sent on %s, without x-powered-by', async (pathName) => {
    const response = await api().get(pathName);

    expect(response.status).toBe(200);
    expect(response.headers).not.toHaveProperty('x-powered-by');
    expect(response.headers['content-security-policy']).toContain("script-src 'self'");
    expect(response.headers['x-content-type-options']).toBe('nosniff');
    expect(response.headers['strict-transport-security']).toBe('max-age=31536000');
    // Self-hosted installs may serve plain HTTP on a LAN address, where this
    // directive would upgrade the SPA's own scripts to an https URL that fails.
    expect(response.headers['content-security-policy']).not.toContain('upgrade-insecure-requests');
  });
});
