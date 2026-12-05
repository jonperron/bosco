import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { beforeEach, describe, expect, it } from 'vitest';

import { api, BLACKBOX_WEB_DIST } from './api-target.js';

// The fixture files go into the directory the server under test serves (the runner's scratch
// WEB_DIST, under a dot segment); without one, these tests are skipped.
const webDist = BLACKBOX_WEB_DIST ?? '';

beforeEach(() => {
  if (BLACKBOX_WEB_DIST === undefined) return;
  writeFileSync(
    path.join(webDist, 'index.html'),
    '<!doctype html><html><head><title>Bosco</title></head><body><div id="root"></div></body></html>',
  );
});

describe.skipIf(BLACKBOX_WEB_DIST === undefined)('API serving the web distribution', () => {
  it('serves index.html at / and falls back for client-side routes', async () => {
    const root = await api().get('/');
    expect(root.status).toBe(200);
    expect(root.text).toContain('id="root"');

    const deep = await api().get('/some/client/route');
    expect(deep.status).toBe(200);
    expect(deep.text).toContain('id="root"');
  });

  it('never falls back to the SPA for unregistered API routes', async () => {
    for (const pathName of ['/api/nonexistent', '/api/a/b', '/api', '/API/nonexistent']) {
      const response = await api().get(pathName);
      expect(response.status, `GET ${pathName}`).toBe(404);
      expect(response.text, `GET ${pathName}`).not.toContain('id="root"');
    }
  });

  it('keeps registered API routes ahead of the static files', async () => {
    const apiRoute = await api().get('/api/health');
    expect(apiRoute.status).toBe(200);
    expect(apiRoute.body['status']).toBe('ok');
  });
});

// A dist under a dot segment (~/.local/..., .claude/worktrees/...) must still
// serve deep links, while dotfiles inside the dist stay private.
describe.skipIf(BLACKBOX_WEB_DIST === undefined)(
  'API serving a web distribution under a dot-segment path',
  () => {
    beforeEach(() => {
      expect(webDist, 'the web distribution must sit under a dot segment').toMatch(/[/\\]\./);
      mkdirSync(path.join(webDist, '.git'), { recursive: true });
      writeFileSync(path.join(webDist, 'index.html'), '<div id="root"></div>');
      writeFileSync(path.join(webDist, '.secret'), 'SECRET-VALUE');
      writeFileSync(path.join(webDist, '.git', 'config'), 'SECRET-GIT');
    });

    it('falls back to index.html for client-side routes', async () => {
      const deep = await api().get('/people/42');
      expect(deep.status).toBe(200);
      expect(deep.text).toContain('id="root"');
    });

    it('never serves dotfiles from inside the distribution', async () => {
      for (const pathName of ['/.secret', '/.git/config', '/assets/%2e%2e/.secret']) {
        const response = await api().get(pathName);
        expect(response.text, `GET ${pathName}`).not.toContain('SECRET');
      }
    });
  },
);
