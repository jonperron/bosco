import { createHash } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

// Runs on the tsc output (see the generate:openapi script): tsx and other esbuild runners drop
// emitDecoratorMetadata, and Nest then loses DTO body and parameter types.
import { createApp } from '../dist/app.factory.js';
import { HealthController } from '../dist/health/health.controller.js';
import { REGISTERED_MODULES } from '../dist/modules/registry.js';
import { buildOpenapiDocument } from '../dist/openapi.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const target = path.resolve(here, '../openapi.json');

/**
 * Regenerates the committed OpenAPI contract from the live routes.
 * The output is key-sorted (objects only, arrays keep their order) so a
 * diff only shows real contract changes.
 */
function sortDeep(value) {
  if (Array.isArray(value)) {
    return value.map(sortDeep);
  }
  if (value !== null && typeof value === 'object') {
    const sorted = {};
    for (const key of Object.keys(value).sort()) {
      sorted[key] = sortDeep(value[key]);
    }
    return sorted;
  }
  return value;
}

// The contract does not depend on configuration (both auth modes declare the same routes):
// a placeholder lets the app boot without a .env. Nothing connects to it: the pools are lazy.
// Its password only feeds the module roles' derived passwords, which modules require.
const PLACEHOLDER_ENV = {
  DATABASE_URL: 'postgres://openapi:openapi@db.invalid/openapi',
};

async function main() {
  // Guard: without decorator metadata the contract silently loses request bodies and params.
  if (Reflect.getMetadata('design:paramtypes', HealthController) === undefined) {
    throw new Error('The API build has no decorator metadata: compile it with tsc.');
  }
  Object.assign(process.env, PLACEHOLDER_ENV);
  // Every registered module, whatever BOSCO_MODULES says: one contract for every install.
  const enabledModules = REGISTERED_MODULES.map((module) => module.name);
  const app = await createApp({ apiDocs: true, enabledModules });
  const document = buildOpenapiDocument(app);
  await app.close();

  const serialised = `${JSON.stringify(sortDeep(document), null, 2)}\n`;
  writeFileSync(target, serialised);

  const digest = createHash('sha256').update(serialised).digest('hex').slice(0, 12);
  console.log(`openapi.json written (${digest})`);
}

await main();
