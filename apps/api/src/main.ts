import { createRequire } from 'node:module';
import path from 'node:path';

import 'reflect-metadata';

import { runMigrations, type Database } from '@bosco/db';
import { Logger } from '@nestjs/common';

import { assertMasterKeyMatchesState, MASTER_KEY } from './crypto/master-key.js';
import { createApp, readPackageVersion } from './app.factory.js';
import { EnvValidationError, loadEnv } from './config/env.js';
import { AuthService, GOOGLE_ISSUER } from './auth/auth.service.js';
import { resolveOidcIssuer } from './auth/test-issuer.js';
import { DATABASE } from './database/database.module.js';
import { startEnabledModules } from './modules/modules.module.js';

const logger = new Logger('main');

/** Composition root: loads the env once, migrates the database, then listens. */
async function bootstrap(): Promise<void> {
  // The optional .env file lives next to package.json. src/ and dist/ are
  // both one level below the package root, so '../package.json' fits both;
  // a bare './package.json' would not, and resolve() never walks up.
  const packageDir = path.dirname(createRequire(__filename).resolve('../package.json'));
  const env = loadEnv(path.join(packageDir, '.env'));
  const version = readPackageVersion(__filename);
  const oidcIssuer = resolveOidcIssuer(process.env, env.GOOGLE_AUTH_ENABLED);
  if (oidcIssuer !== GOOGLE_ISSUER) {
    logger.warn(`Test OIDC issuer override: signing in through ${oidcIssuer}, not Google`);
  }
  const app = await createApp({
    version,
    webDist: env.WEB_DIST,
    apiDocs: env.API_DOCS_ENABLED,
    oidcIssuer,
    enabledModules: env.BOSCO_MODULES,
  });
  // Advisory-locked: instances starting together queue, and only one applies each migration.
  try {
    await runMigrations(app.get<Database>(DATABASE));
    // After the migrations: the state table may not exist before them.
    const masterKey = app.get<Uint8Array | null>(MASTER_KEY);
    if (masterKey !== null)
      await assertMasterKeyMatchesState(app.get<Database>(DATABASE), masterKey);
    // After the key check: module workers may encrypt or decrypt as soon as they start.
    await startEnabledModules(app);
    if (!env.GOOGLE_AUTH_ENABLED) await app.get(AuthService).localAccount();
  } catch (error) {
    // Close the pool, or the failed process lingers until its idle connections time out.
    await app.close();
    throw error;
  }
  // Local mode forces a loopback HOST; its container (compose profile `local`) shares the
  // host's network, so that loopback is the machine's own and nothing else reaches it.
  if (env.HOST === null) {
    await app.listen(env.PORT);
  } else {
    await app.listen(env.PORT, env.HOST);
  }
  const shown =
    env.HOST === null ? 'localhost' : env.HOST.includes(':') ? `[${env.HOST}]` : env.HOST;
  logger.log(
    `Bosco API listening on http://${shown}:${env.PORT}/api (${env.GOOGLE_AUTH_ENABLED ? 'Google sign-in' : 'local mode'})`,
  );
}

bootstrap().catch((error: unknown) => {
  if (error instanceof EnvValidationError) {
    for (const issue of error.issues) {
      logger.error(issue);
    }
  } else {
    logger.error(error instanceof Error ? (error.stack ?? error.message) : String(error));
  }
  process.exitCode = 1;
});
