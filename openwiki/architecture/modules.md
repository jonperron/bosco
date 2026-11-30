---
type: architecture
title: Module framework
description: How a module declares itself (manifest), gets its own Postgres role and schema, is enabled by BOSCO_MODULES, mounts its routes under /api/modules/<name>, and reaches core data only through the core contract API.
tags: [architecture, modules, postgres, rights, nestjs]
sources:
  - resource: repo://packages/module-sdk/src/index.ts
  - resource: repo://packages/db/src/modules.ts
  - resource: repo://apps/api/src/modules/modules.module.ts
  - resource: repo://apps/api/src/modules/core-contract.ts
  - resource: repo://apps/api/src/modules/registry.ts
  - resource: repo://apps/api/src/crypto/manager-keys.service.ts
  - resource: repo://modules/fixture/src/index.ts
  - resource: repo://docs/modules.en.md
  - resource: repo://packages/module-sdk/test/module-boundaries.test.ts
---

# Module framework

Lot 7 of the socle v0. A module is a workspace under `modules/<name>/` that
the API compiles in and mounts when `BOSCO_MODULES` names it. The principle:
a module never reads another module's tables, nor the core's; it reaches core
data only through the core contract API.

## Manifest (`@bosco/module-sdk`)

A module exports a `ModuleManifest`: `name` (lowercase words joined by
single hyphens, at most 40 characters), `version`, `rights` (`people:read`,
`crypto`), `controllers`, optional `providers`, and the absolute path of its
Drizzle `migrationsFolder`. Its services inject two tokens of the SDK:

- `CORE_CONTRACT`: request-scoped `CoreContract` for the signed-in manager:
  `people.list()`, `people.find(id)` (id and display name only, through the
  same `@bosco/db` access functions as the core's routes), `encrypt` and
  `decrypt` (through `ManagerKeysService`, always for the session's manager,
  purpose prefixed `module:<name>:` by the core; the service's 501 and 409
  reach the module as `EncryptionNotConfiguredError` and
  `NoManagerKeyError`). A call whose right the manifest omits throws.
- `MODULE_DATABASE`: a Drizzle client connected as the module's own role.

## Isolation in Postgres (`@bosco/db`, `setUpModules`)

At startup, after the core migrations, `migrateEnabledModules` (API) calls
`setUpModules` under the advisory lock `bosco.modules`. For each enabled
module it:

1. creates the role `bosco_m_<db tag>_<name>` if missing: `LOGIN NOINHERIT`,
   no superuser, createdb, createrole, replication or bypassrls. The tag is
   a hash of the database name, as roles are cluster-wide;
2. sets its password to an HMAC of the app user's password, sent as a SCRAM
   verifier so the plain password never appears in a server log;
3. sets its `search_path` to `module_<name>` (hyphens become underscores),
   creates that schema (owned by the app user) and grants the role `USAGE`
   and `CREATE` on it, nothing else;
4. applies the module's pending migrations as the module role, journaled in
   `module_<name>.__bosco_migrations` (Drizzle's own migrator needs `CREATE`
   on the database, which the role does not have).

The module role holds no grant on `core` or `drizzle`: Postgres answers
`42501` to any read of them (tested in
`packages/db/test/modules.integration.test.ts` and
`apps/api/test/modules/modules.integration.test.ts`). The app user needs
`CREATEROLE` and `CREATE` on the database; the compose Postgres user is a
superuser.

## Activation and routes (API)

`BOSCO_MODULES` is a comma list parsed by `validateEnv`; `createApp`
resolves it against `REGISTERED_MODULES` (static, empty until the example
module lands) and refuses to start on an unknown name. Each enabled module
becomes its own Nest module, mounted by `RouterModule` under
`/api/modules/<name>/`, with `ManagerRoute()` (session + manager guards)
applied to every controller. A disabled module is not mounted: its routes
answer 404 and its schema and rows stay. The OpenAPI contract is generated
with every registered module enabled, so it does not depend on the env.

## Threat model (user decision, 2026-11-30)

Modules are trusted, reviewed first-party code compiled into the image, and
run in the same Node process as the API. The per-module role guards against
a module's mistakes, not against a hostile module. On a shared Postgres
cluster, run `REVOKE CONNECT ON DATABASE <db> FROM PUBLIC`. `DATABASE_URL`
must carry the app user's password when modules are enabled (`moduleRole`
throws otherwise). Writing a module: see `docs/modules.en.md` (tables are
plain `pgTable`, never `pgSchema`; catch `EncryptionNotConfiguredError` and
`NoManagerKeyError`).

## Boundaries in code

`packages/module-sdk/test/module-boundaries.test.ts` scans every
`modules/*` workspace and fails on a dependency or import of any `@bosco/*`
package other than `@bosco/module-sdk`, or a relative import leaving the
module's folder.

## Not wired yet

- Events and jobs (pg-boss) and the example module come in later steps.
