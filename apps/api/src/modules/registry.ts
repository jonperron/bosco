import { careerModule } from '@bosco/module-career';
import { exampleNotesModule } from '@bosco/module-example-notes';
import type { ModuleManifest } from '@bosco/module-sdk';

import { EnvValidationError } from '../config/env.js';

/**
 * Every module compiled into this image; BOSCO_MODULES picks among them. Static on purpose: no
 * module code is ever loaded from outside the build.
 */
export const REGISTERED_MODULES: readonly ModuleManifest[] = [careerModule, exampleNotesModule];

/** The manifests BOSCO_MODULES names, in its order; an unknown name stops the application. */
export function resolveEnabledModules(
  registered: readonly ModuleManifest[],
  names: readonly string[],
): ModuleManifest[] {
  const unknown = names.filter((name) => !registered.some((module) => module.name === name));
  if (unknown.length > 0) {
    const known = registered.map((module) => module.name).join(', ') || 'none';
    throw new EnvValidationError([
      `BOSCO_MODULES names unknown modules: ${unknown.join(', ')} (registered: ${known})`,
    ]);
  }
  return names.flatMap((name) => registered.filter((module) => module.name === name));
}

/** Each module MODULE_RETENTION_DAYS names must be compiled in and declare a purge hook. */
export function assertModuleRetention(
  registered: readonly ModuleManifest[],
  retention: Readonly<Record<string, number>>,
): void {
  const unusable = Object.keys(retention).filter(
    (name) => registered.find((module) => module.name === name)?.purge === undefined,
  );
  if (unusable.length > 0) {
    // A silently ignored setting would hide a misconfigured install.
    throw new EnvValidationError([
      `MODULE_RETENTION_DAYS names modules that have no purge hook: ${unusable.join(', ')}`,
    ]);
  }
}
