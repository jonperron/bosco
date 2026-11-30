# Modules

A module adds a management feature to bosco without touching the core. It is
first-party code, reviewed, and compiled into the Docker image.

## Threat model (decided 2026-11-30)

Modules are trusted. A module runs in the same Node process as the API, so it
can do anything the API can. The per-module Postgres role (own schema, no
grant on `core`) guards against a module's mistakes, such as a query on the
wrong table. It does not guard against a hostile module. Only enable modules
you have reviewed.

On a Postgres cluster shared with other applications, also run
`REVOKE CONNECT ON DATABASE <bosco database> FROM PUBLIC;`, so that roles
outside bosco cannot connect to its database.

## Enabling modules

Set `BOSCO_MODULES` to a comma-separated list of module names (for example
`BOSCO_MODULES=example-notes`). Empty or unset means no module. An unknown
name stops the API at startup. A disabled module is not mounted: its routes
answer 404, and its schema and rows stay in place.

## Deploy privileges

At startup the API creates, for each enabled module, a Postgres role and a
schema `module_<name>`. So:

- the database user of `DATABASE_URL` needs `CREATEROLE` and `CREATE` on the
  database (the compose Postgres user already has both);
- `DATABASE_URL` must carry that user's password when modules are enabled:
  the module roles' passwords are derived from it, and the API refuses to
  start without one.

## Writing a module

1. Manifest. Export a `ModuleManifest` from `@bosco/module-sdk`: `name`
   (lowercase words joined by hyphens, 40 characters at most), `version`,
   `rights` (`people:read`, `crypto`), `controllers`, optional `providers`,
   and the absolute path of the Drizzle `migrationsFolder`. Routes are
   mounted under `/api/modules/<name>/`, for signed-in managers only. A
   module depends on no `@bosco/*` package other than `@bosco/module-sdk`;
   a test enforces it.
2. Contract. Services inject `CORE_CONTRACT` (people of the current manager,
   id and display name only; `encrypt` and `decrypt` with the manager's key)
   and `MODULE_DATABASE` (a Drizzle client as the module's own role). A call
   whose right the manifest omits throws. A module never reads core tables.
3. Tables. Declare them with a plain `pgTable('item', ...)`, and never with
   `pgSchema`: the framework creates the schema `module_<name>` and sets the
   role's `search_path` to it, so the same table and migration land in the
   right schema.
4. Encryption errors. `encrypt` and `decrypt` can reject with
   `EncryptionNotConfiguredError` (the install has no master key) or
   `NoManagerKeyError` (the manager has not created their key yet). Catch
   both and answer the manager with a clear message.
