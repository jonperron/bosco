import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, describe, expect, it } from 'vitest';

// A module reaches the core only through @bosco/module-sdk: never @bosco/db (core tables), the
// API, the crypto package, or another module. The database refuses it too; this catches it first.
// Nor the Nest container (@nestjs/core: ModuleRef reaches every core provider), the app's
// configuration (@nestjs/config, process.env: the app's database credentials), or a raw driver.
// Modules are first-party code compiled into the image; this guards against mistakes, not malice.
const FORBIDDEN_PACKAGES = ['@nestjs/core', '@nestjs/config', 'pg', 'postgres', 'pg-boss'];

const MODULES_DIR = fileURLToPath(new URL('../../../modules', import.meta.url));
const IMPORT = /(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)['"]([^'"]+)['"]/g;

function sourceFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      return ['node_modules', 'dist', 'coverage'].includes(entry.name) ? [] : sourceFiles(full);
    }
    return /\.(ts|tsx|mts|cts|js|mjs|cjs)$/.test(entry.name) ? [full] : [];
  });
}

function forbidden(specifier: string, file: string, moduleDir: string): boolean {
  if (specifier.startsWith('.')) {
    const relative = path.relative(moduleDir, path.resolve(path.dirname(file), specifier));
    return relative.startsWith('..') || path.isAbsolute(relative);
  }
  if (FORBIDDEN_PACKAGES.some((name) => specifier === name || specifier.startsWith(`${name}/`))) {
    return true;
  }
  return specifier.startsWith('@bosco/') && specifier !== '@bosco/module-sdk';
}

/** Every import or dependency of the module that crosses its boundary, as readable lines. */
function boundaryViolations(moduleDir: string): string[] {
  const manifest = JSON.parse(readFileSync(path.join(moduleDir, 'package.json'), 'utf8')) as {
    dependencies?: Record<string, string>;
    devDependencies?: Record<string, string>;
    peerDependencies?: Record<string, string>;
  };
  const dependencies = Object.keys({
    ...manifest.dependencies,
    ...manifest.devDependencies,
    ...manifest.peerDependencies,
  })
    .filter((name) => forbidden(name, moduleDir, moduleDir))
    .map((name) => `package.json depends on ${name}`);
  const imports = sourceFiles(moduleDir).flatMap((file) => {
    const source = readFileSync(file, 'utf8');
    const crossings = [...source.matchAll(IMPORT)]
      .map((match) => match[1] ?? '')
      .filter((specifier) => forbidden(specifier, file, moduleDir))
      .map((specifier) => `${path.relative(moduleDir, file)} imports ${specifier}`);
    return /\bprocess\.env\b/.test(source)
      ? [...crossings, `${path.relative(moduleDir, file)} reads process.env`]
      : crossings;
  });
  return [...dependencies, ...imports];
}

const scratch = mkdtempSync(path.join(tmpdir(), 'bosco-boundaries-'));
afterAll(() => rmSync(scratch, { recursive: true, force: true }));

describe('module boundaries', () => {
  const modules = readdirSync(MODULES_DIR, { withFileTypes: true }).filter((entry) =>
    entry.isDirectory(),
  );

  it('finds the modules to check', () => {
    expect(modules.length).toBeGreaterThan(0);
  });

  it.each(modules.map((entry) => entry.name))('%s imports only @bosco/module-sdk', (name) => {
    expect(boundaryViolations(path.join(MODULES_DIR, name))).toEqual([]);
  });

  it('names each crossing: core data, another module, a relative path out of the module', () => {
    const moduleDir = path.join(scratch, 'bad');
    mkdirSync(path.join(moduleDir, 'src'), { recursive: true });
    writeFileSync(
      path.join(moduleDir, 'package.json'),
      JSON.stringify({ dependencies: { '@bosco/db': 'workspace:^', '@bosco/module-sdk': '1' } }),
    );
    writeFileSync(
      path.join(moduleDir, 'src/index.ts'),
      [
        "import { person } from '@bosco/db';",
        "import type { X } from '@bosco/module-other';",
        "import { y } from '../../other/src/y.js';",
        "const z = await import('@bosco/api');",
        "import { ModuleRef } from '@nestjs/core';",
        "import pg from 'pg';",
        'const url = process.env.DATABASE_URL;',
        "import { ok } from './ok.js';",
        "import { CORE_CONTRACT } from '@bosco/module-sdk';",
      ].join('\n'),
    );
    expect(boundaryViolations(moduleDir)).toEqual([
      'package.json depends on @bosco/db',
      'src/index.ts imports @bosco/db',
      'src/index.ts imports @bosco/module-other',
      'src/index.ts imports ../../other/src/y.js',
      'src/index.ts imports @bosco/api',
      'src/index.ts imports @nestjs/core',
      'src/index.ts imports pg',
      'src/index.ts reads process.env',
    ]);
  });
});
