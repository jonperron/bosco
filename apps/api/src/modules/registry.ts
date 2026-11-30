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
