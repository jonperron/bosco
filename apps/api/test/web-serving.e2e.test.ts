import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { tmpdir } from 'node:os';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import {
  api,
  BLACKBOX_WEB_DIST,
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

describe.skipIf(!servesWebDist)('API serving the web distribution', () => {
  it('serves index.html at / and falls back for client-side routes', async () => {
    runningApp = await inProcess(() => createApp({ webDist, version: '9.9.9-test' }));

    const root = await api(runningApp).get('/');
    expect(root.status).toBe(200);
    expect(root.text).toContain('id="root"');

    const deep = await api(runningApp).get('/some/client/route');
    expect(deep.status).toBe(200);
    expect(deep.text).toContain('id="root"');
  });

  it('never falls back to the SPA for unregistered API routes', async () => {
    runningApp = await inProcess(() => createApp({ webDist, version: '9.9.9-test' }));

    for (const pathName of ['/api/nonexistent', '/api/a/b', '/api', '/API/nonexistent']) {
      const response = await api(runningApp).get(pathName);
      expect(response.status, `GET ${pathName}`).toBe(404);
      expect(response.text, `GET ${pathName}`).not.toContain('id="root"');
    }
  });

  it('keeps registered API routes ahead of the static files', async () => {
    runningApp = await inProcess(() => createApp({ webDist, version: '9.9.9-test' }));

    const apiRoute = await api(runningApp).get('/api/health');
    expect(apiRoute.status).toBe(200);
    expect(apiRoute.body['status']).toBe('ok');
  });
});

// A dist under a dot segment (~/.local/..., .claude/worktrees/...) must still
// serve deep links, while dotfiles inside the dist stay private.
describe.skipIf(!servesWebDist)('API serving a web distribution under a dot-segment path', () => {
  let dottedRoot: string;
  let dottedDist: string;

  beforeEach(() => {
    dottedRoot = mkdtempSync(path.join(tmpdir(), 'bosco-web-dist-'));
    dottedDist = BLACKBOX_WEB_DIST ?? path.join(dottedRoot, '.dotted', 'dist');
    expect(dottedDist, 'the web distribution must sit under a dot segment').toMatch(/[/\\]\./);
    mkdirSync(path.join(dottedDist, '.git'), { recursive: true });
    writeFileSync(path.join(dottedDist, 'index.html'), '<div id="root"></div>');
    writeFileSync(path.join(dottedDist, '.secret'), 'SECRET-VALUE');
    writeFileSync(path.join(dottedDist, '.git', 'config'), 'SECRET-GIT');
  });

  afterEach(() => {
    rmSync(dottedRoot, { recursive: true, force: true });
  });

  it('falls back to index.html for client-side routes', async () => {
    runningApp = await inProcess(() => createApp({ webDist: dottedDist, version: '9.9.9-test' }));

    const deep = await api(runningApp).get('/people/42');
    expect(deep.status).toBe(200);
    expect(deep.text).toContain('id="root"');
  });

  it('never serves dotfiles from inside the distribution', async () => {
    runningApp = await inProcess(() => createApp({ webDist: dottedDist, version: '9.9.9-test' }));

    for (const pathName of ['/.secret', '/.git/config', '/assets/%2e%2e/.secret']) {
      const response = await api(runningApp).get(pathName);
      expect(response.text, `GET ${pathName}`).not.toContain('SECRET');
    }
  });
});
