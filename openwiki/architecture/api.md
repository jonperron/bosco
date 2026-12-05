---
type: application
title: API application (NestJS, legacy)
description: How apps/api boots, validates its environment, migrates the core and module schemas, signs managers in, enforces rights on the people, team and manager-key routes, hosts enabled modules, and serves the built web app on the same port.
tags: [api, nestjs, configuration, security, health, modules, encryption]
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
sources:
  - id: openwiki-source-ec46bf0d04d6926ce46b7842
    resource: repo://apps/api/scripts/generate-openapi.mjs
  - id: openwiki-source-5f5698afcf9a6a239ca065c8
    resource: repo://apps/api/src/app.factory.ts
  - id: openwiki-source-1ac92a537541dc012895d5ce
    resource: repo://apps/api/src/app.module.ts
  - id: openwiki-source-7c7a4c4b81e392d6121624b8
    resource: repo://apps/api/src/config/env.ts
  - id: openwiki-source-86aee1903912632eae66cff3
    resource: repo://apps/api/src/config/web-dist.ts
  - id: openwiki-source-21ae2b3d09bb360e3ca0d453
    resource: repo://apps/api/src/health/health.controller.ts
  - id: openwiki-source-ed46aa6fb1d96455559922f6
    resource: repo://apps/api/src/health/health.module.ts
  - id: openwiki-source-883fc4e70166c3b8c402802a
    resource: repo://apps/api/src/health/health.service.ts
  - id: openwiki-source-ac07cae48b06bdae0960d54e
    resource: repo://apps/api/src/main.ts
  - id: openwiki-source-dcfa03fd0cea392abf30ad3d
    resource: repo://apps/api/src/modules/modules.module.ts
  - id: openwiki-source-bfa9a5acb3a076cd937f5f4b
    resource: repo://apps/api/test/health.e2e.test.ts
  - id: openwiki-source-3a661c1b416d46c7fba40545
    resource: repo://apps/api/test/modules/modules.integration.test.ts
  - id: openwiki-source-141b10f6874921bf0f5db7d7
    resource: repo://apps/api/test/validation.e2e.test.ts
  - id: openwiki-source-b5c0c54a3f3a3b608c18533d
    resource: repo://apps/api/test/web-serving.e2e.test.ts
  - id: openwiki-source-c686fe0cfe191d5316bf9e65
    resource: repo://apps/api/vitest.config.ts
  - id: openwiki-source-1ff8d6f905ce8f5f1277f4d6
    resource: repo://apps/api/vitest.integration.config.ts
  - id: openwiki-source-bb1ebe868e35e9e500714501
    resource: repo://Dockerfile
  - id: openwiki-source-0b2fbb001bfce963be344f52
    resource: repo://docs/install.en.md
generated: { by: "claude-code", at: "2026-12-05T12:51:12.137Z" }
---

# API application (NestJS, legacy)

`apps/api` (`@bosco/api`) is the NestJS backend the socle v0 was first built on.
Since lot R7 it is no longer the runtime: the Docker image ships the Rust binary
`bosco-api` (see [Rust API crate](rust-api.md)), and the Nest code stays in the
repository as the legacy stack an install can roll back to (`docs/install.en.md`,
"Rolling back": redeploy the previous Nest image; jobs queued in `bosco_jobs` are
not seen by Nest, and a database the Rust image created from empty has no Drizzle
journal, so it cannot roll back). Its suites and its OpenAPI document remain the
reference the Rust port is checked against. It
carries no management feature of its own: one typed health route, sign-in (`src/auth`,
see `docs/authentication.en.md`: local mode by default, Google Workspace
opt-in; in Google mode `POST /api/auth/logout` ends the current session and
`POST /api/auth/logout-everywhere` every session of the signed-in account,
both behind the `Origin` check and 404 in local mode; Google sessions last
1 hour, and `GET /api/auth/login?silent=1` adds `prompt=none`), the rights layer, the
person routes and the team routes (lot 5), the manager-key routes and
master key rotation (see [Encryption](encryption.md)), the hosting of the
modules enabled by `BOSCO_MODULES` under `/api/modules/<name>` (see
[Module framework](modules.md)), the OpenAPI contract, and the serving of the
built frontend. See
[OpenAPI contract flow](openapi-contract.md) for how the routes become the
committed contract, and [Web application](web.md) for the client side.

## Entry points

| File | Role |
| --- | --- |
| `src/main.ts` | Composition root: loads `.env`, reads the package version, resolves the OIDC issuer (Google; the test-only `BOSCO_TEST_OIDC_ISSUER` of `src/auth/test-issuer.ts`, see [black-box tests](../workflows/black-box-api-tests.md)), calls `createApp`, applies the core migrations, checks the master key, starts the enabled modules (their migrations and job workers), listens on `PORT`. |
| `src/app.factory.ts` | `createApp(options)`: builds the fully wired app without listening. Shared by `main.ts`, the tests and the OpenAPI generator. |
| `src/app.module.ts` | `registerAppModule(version, oidcIssuer, enabledModules, registeredModules)`: root dynamic module (global `ConfigModule`, `DatabaseModule`, `HealthModule`, global `AuthModule`, `RightsModule`, `CryptoModule`, `PeopleModule`, `TeamsModule`, `GdprModule`, `ModulesModule.register(enabledModules, registeredModules)`). |
| `src/rotate-master-key.ts` | Entry of the master key rotation command (no HTTP route). |
| `scripts/generate-openapi.mjs` | Regenerates `openapi.json` from a `createApp` instance. |

Scripts (`apps/api/package.json`): `dev` (tsc watch plus `node --watch dist`), `build` (tsc),
`start` (`node dist/main.js`), `generate:openapi`, `test` (Vitest).

## Boot sequence

1. `main.ts` resolves the package directory from `../package.json` (works
   from both `src/` and `dist/`) and calls `loadEnv(<package>/.env)`.
2. `loadEnv` loads the optional `.env` (a missing file is normal; any other
   read error is fatal) and runs `validateEnv` on `process.env`.
3. `readPackageVersion` reads the version once; it is injected into the
   health feature through the `APP_VERSION` DI token, so nothing else
   depends on `package.json`.
4. `createApp` resolves the enabled modules from `BOSCO_MODULES` and wires
   middleware and pipes. Then, closing the app if any step fails:
   `runMigrations` (advisory-locked) applies the core migrations, the
   master key (if configured) must match `core.master_key_state`, then
   `startEnabledModules` creates each enabled module's role and schema,
   applies its migrations and starts its pg-boss job workers (the Nest
   queue; the Rust image uses `bosco_jobs` instead) (after the key
   check, since a worker may encrypt as soon as it starts), and in local
   mode the implicit local account is ensured. Then `app.listen(env.PORT[, env.HOST])`.
5. Any startup failure logs each `EnvValidationError` issue (or the stack)
   and sets `process.exitCode = 1`.

## Configuration

Variables are declared in `ENV_KEYS` (`src/config/env.ts`, sample in
`apps/api/.env.example`). Required, the API refuses to start without it:
`DATABASE_URL`. With `GOOGLE_AUTH_ENABLED=true` (Google mode), also
`PUBLIC_URL` (https except on localhost), `GOOGLE_CLIENT_ID`,
`GOOGLE_CLIENT_SECRET`, `GOOGLE_WORKSPACE_DOMAIN`; in local mode (the
default) setting any of them refuses startup (see
`docs/authentication.en.md`). `HOST` is optional: local mode accepts only a
loopback IP and defaults to `127.0.0.1`, Google mode defaults to every
interface. Optional:

| Variable | Default | Validation |
| --- | --- | --- |
| `PORT` | `3000` | decimal integer in 1–65535 |
| `API_DOCS_ENABLED` | `false` | `true` / `false` (case-insensitive), else error |
| `ONE_ON_ONE_SHARING` | `false` | same; see Rights below |
| `WEB_DIST` | sibling `apps/web/dist` if it exists | blank means unset |
| `BOSCO_MASTER_KEY_FILE` | unset: no encryption | path of a file holding the base64 32-byte master key; a missing or malformed file stops startup |
| `BOSCO_MODULES` | empty: no module | comma-separated module names (lowercase words joined by hyphens), duplicates dropped; a malformed or unregistered name stops startup |

`ENV_KEYS` also declares `BOSCO_CURRENCY` (the installation currency, given
to modules through the core contract) and the retention windows `AUDIT_LOG_RETENTION_DAYS`,
`DEPARTED_PEOPLE_RETENTION_DAYS`, `MODULE_RETENTION_DAYS` and
`JOB_RETENTION_DAYS` (see [GDPR](gdpr.md)).

Malformed values stop the app with an `EnvValidationError` naming the
variable; unknown host variables are ignored. `ConfigModule` is registered
with `ignoreEnvFile: true` and the same `validateEnv`, so the `.env` file is
read only once, in `main.ts`.

## Request pipeline

`createApp` applies, in order:

- **Helmet** with its default CSP, minus `upgrade-insecure-requests` (it
  would break a plain-HTTP LAN install) and with HSTS `includeSubDomains`
  off (the operator owns subdomains).
- **SPA serving** when a web distribution resolves (see below).
- Global prefix **`/api`**.
- A global **`ValidationPipe`** with `whitelist` and
  `forbidNonWhitelisted`: unknown body fields are a 400, never dropped or
  mass-assigned.
- **Swagger UI** at `/api/docs` only when `apiDocs` is true (off by default).
- Shutdown hooks, then `app.init()`.

Logger levels are `error`, `warn`, `log`; debug and verbose stay off.

## Serving the frontend

`resolveWebDist` (`src/config/web-dist.ts`) picks the explicit `WEB_DIST`
(made absolute) or the sibling `apps/web/dist`, or returns `null` so the API
boots alone (unit tests, API-only deploys). When a directory resolves, the
app serves its static files and falls back to `index.html` for any
`GET`/`HEAD` request that is not under `/api`, so client-side deep links
(for example `/people/42`) load the SPA while unknown API paths still 404.
The fallback uses `sendFile` with `root: webDist`, so a dot segment above
the distribution (such as `~/.local/...`) does not turn deep links into 404s,
while dotfiles inside it are still refused.

This is the production layout: one process, one port. In development, Vite
serves the frontend and proxies `/api` to this app instead.

## Health feature

`HealthModule.register(version)` provides `HealthService` and
`HealthController`. `GET /api/health` returns `HealthResponse`:
`status: 'ok'`, the package `version`, and `uptimeSeconds` (floored process
uptime). The `@ApiProperty` decorators on `HealthResponse` are what the
OpenAPI contract describes.

## Rights (lot 5)

One role, manager. A manager is the person their account is linked to
(`account.person_id`); every right derives from current manager
attachments. `src/rights/`:

- `ManagerRoute()` (`manager.guard.ts`): class or method decorator for
  every route on people or teams. It applies `SessionGuard` then
  `ManagerGuard`, which answers 403 when the account is linked to no person
  and sets `request.managerId`; `@ManagerId()` reads it in a handler.
- Beyond that, the feature service checks the target and answers **404**
  (never 403) for anything the manager does not manage, existing or not, so
  a route never reveals what exists. A manager sees only the people whose
  current attachment names them: no N+2, no transitive access.
- `canReadArchivedOneOnOne` (`one-on-one.ts`, wrapped by `RightsService`
  with the `ONE_ON_ONE_SHARING` setting): an archived 1:1 note is readable
  by its author; with sharing on, also by the person's current manager
  when the author is a previous manager of the person (`wasManagerOf`). No
  notes table yet: notes arrive with a module.

`AuthModule` is global so any feature module can use `SessionGuard`.

## Write limit

`SessionGuard` also counts each write (POST, PUT, PATCH, DELETE) of an
authenticated route against its account, in `WriteLimiter`
(`src/auth/write-limit.ts`, a singleton provider of `AuthModule`): past 60
writes in a fixed 60-second window it answers **429** with `Retry-After` (the
seconds left in the window). Reads are never counted. The count runs after the
Origin and session checks, so a refused or anonymous request never spends an
account's budget. Keyed by account id, not IP (local mode and proxies share
one). Fixed constants, no setting. The windows live in memory, swept once per
window so idle accounts are forgotten; a multi-instance deploy would need a
shared store (`shortcut:` comment). The first refusal of a window logs a
warning with the account id. Purpose: one account cannot keep the
10-connection database pool busy. Routes outside `SessionGuard` (sign-in,
logout) are not counted.

## People feature

`PeopleModule` (`src/people/`), all under `ManagerRoute()`:

| Route | Does | Errors |
| --- | --- | --- |
| `GET /api/people` | the caller's people, by name | |
| `POST /api/people` | creates a person managed by the caller | 400, 409 email held |
| `GET /api/people/:id` | one person | 400 malformed id, 404 |
| `PATCH /api/people/:id` | `displayName` and/or `email` | 400, 404, 409 email held, or the person signs in (their email follows their account) |
| `POST /api/people/:id/handover` | `{ toManagerEmail }` (ASCII, case-insensitive): the caller hands the person to the signed-in manager with that email (204); managers are never listed. It also ends the person's open memberships in the caller's teams | 404, 422 `new_manager_not_eligible` (no such manager, the caller, or the person; one body for all), 409 cycle, 503 busy with `Retry-After` |
| `GET /api/people/:id/export` | the GDPR export of one person as a JSON attachment (`Cache-Control: no-store`); allowed for the person's current manager or the manager exporting themselves; see [GDPR](gdpr.md) | 404 (anyone else), 403 unlinked account |
| `POST /api/people/import` | `text/csv` body: creates the new people under the caller, renames the ones they manage (200 `{ created, updated }`) | 422 `people_csv_invalid`, 413 `payload_too_large`, 415 `unsupported_media_type` |

Bodies are validated DTOs (`people.dto.ts`, name rule in `display-name.ts`: trimmed name, 1-200
characters, no control or format character except ZWJ and ZWNJ, at least one
letter or number; ASCII email up to 320 characters; null refused). Reads and updates
go through `findManagedPerson` / `updateManagedPerson` of `@bosco/db`, which
check the attachment under the people-writes lock. The 409 on an email held by
another person is a known, accepted leak (lot 5).

The writes (create, update, handover, and the first sign-in link) queue on
the people-writes lock of `@bosco/db`; past its 5 s bound it raises
`PeopleWritesBusyError`, which the global `PeopleWritesBusyFilter`
(`src/database/people-writes-busy.filter.ts`, registered by
`DatabaseModule`) turns into **503** with `Retry-After: 5`. The OIDC callback
keeps its own answer: a redirect with `auth_error=failed`, which the web app
shows as "try again".

### People CSV import

`POST /api/people/import` (`people-csv.ts`, `people-csv-body.ts`,
`importManagedPeople` in `packages/db/src/managed-people-import.ts`) is scoped
to the importer. The header names exactly `display_name` and `email`, in any
order: there is no manager column, so a file can neither move anyone to
another manager nor close a cycle (manager changes go through the handover
route). Each row goes through `CreatePersonBody` (`validateSync`), so the
name and email rules are those of the manual routes. A new email creates a
person attached to the caller; the email of a person the caller currently
manages renames them; any other existing email (someone else's report, an
unattached person, the caller, the caller's manager) refuses the whole file
with `not_managed`, which never says who manages them. Only the first such
line is reported, so a request probes one email, as the create route does.

Bounds: `text/csv` bodies up to 1 MiB (body parser registered in
`app.factory.ts`; above it 413 before any guard runs), 5000 rows, a
`statement_timeout` of 5 s on every statement once the people lock is held
(`PeopleImportTimeoutError`, a `PeopleWritesBusyError`: 503 with
`Retry-After: 5`). Renames run as one statement. Errors carry stable codes,
never values, and the web app translates them: 422
`{ statusCode, code: 'people_csv_invalid', problems: [{ line, code }] }` (at
most 100 problems; codes `csv_syntax`, `empty_file`, `invalid_header`,
`too_many_rows`, `field_count`, `display_name_invalid`, `email_invalid`,
`email_duplicate`, `not_managed`), and the 503 bodies carry `code`
(`people_writes_busy` or `people_import_timeout`).

The Google `name` claim goes through the same name rule (`toDisplayName`);
a missing name, or one the rule refuses, falls back to the email, and sign-in
goes on.

## Manager keys (`src/crypto/`)

`CryptoModule` loads the master key from `BOSCO_MASTER_KEY_FILE` at startup.
Unset, the API runs without encryption. After migrations, `main.ts` refuses
to start if the key's fingerprint differs from `core.master_key_state` (no
stored state accepts any key). Routes, under `ManagerRoute()`:

| Route | Does | Errors |
| --- | --- | --- |
| `GET /api/manager-key` | `{ hasKey, encryptionAvailable }` for the caller | |
| `POST /api/manager-key` | creates the caller's key and answers 204 with no body | 409 a key exists (also the losers of concurrent first requests), 501 no master key, 503 `master_key_busy` (a master key rotation is running or was interrupted), 503 `master_key_mismatch` (the API's master key is not the stored one) |

Keys are created only on this explicit request, not at sign-in and not
lazily inside encrypt. `ManagerKeysService` has `encryptFor` and
`decryptFor(managerPersonId, data, purpose)` for in-process use (the future
module contract); a manager without a key gets 409 "no encryption key yet".
No HTTP route encrypts. See `docs/crypto-envelope.en.md`.

Master key rotation is a command, not a route: `pnpm crypto:rotate-master-key
--old-key-file <old> --new-key-file <new> [--batch-size <n>]` (runs
`apps/api/dist/rotate-master-key.js`, reads `DATABASE_URL`; exit 0 done, 1
failed and resumable, 2 bad usage). Run it with every API instance stopped;
it rewraps the stored manager keys in batches and tracks progress in
`core.master_key_state`.

## Modules

`ModulesModule.register(manifests)` (`src/modules/modules.module.ts`) mounts
one Nest module per enabled manifest: its controllers, its providers, a
`MODULE_DATABASE` pool connected as the module's own Postgres role, and the
`CORE_CONTRACT` (`core-contract.ts`). Every module controller is forced
behind `ManagerRoute()`, with the core guards placed before the module's
own, and tagged `module: <name>` in OpenAPI. A module that is not enabled has
no route at all (404). Details in [Module framework](modules.md).

## Teams feature

`TeamsModule` (`src/teams/`), all under `ManagerRoute()`. A team belongs to
the manager named by `team.manager_person_id`: only they see and edit it;
anyone else gets 404, N+2 and previous managers included.

| Route | Does | Errors |
| --- | --- | --- |
| `GET /api/teams` | the teams the caller owns, by name | |
| `POST /api/teams` | `{ name }`: creates a team owned by the caller | 400 |
| `GET /api/teams/:id` | the team and its current members (`personId`, `displayName`, `startedAt`) | 400, 404 |
| `PATCH /api/teams/:id` | `{ name }`: renames | 400, 404 |
| `POST /api/teams/:id/members` | `{ personId }`: adds a person the caller manages now (201) | 400, 404 not your team or not a person you manage now, 409 already a member, 503 |
| `DELETE /api/teams/:id/members/:personId` | ends the open membership (204); the row stays as history | 400, 404 |

The owner is never taken from the body (`TeamNameBody` holds only `name`,
same rules as a person's name; unknown fields are a 400). Members are the
open `core.team_membership` rows whose person the caller manages **now**:
when a member is handed over to another manager, the handover ends their
open memberships in the teams the old manager owns (`team.manager_person_id`),
at the instant of the attachment change and in the same transaction.
Memberships in other teams are untouched; ended rows stay as history.

The writes live in `packages/db/src/teams.ts`. Adding a member does not
take the people-writes lock (it writes no person and no attachment): it
share-locks the person's open attachment in its transaction, so a handover
or import that would end it waits for the insert, and the insert waits at
most 5 s for theirs, then raises `PeopleWritesBusyError` (503 with
`Retry-After`, through `PeopleWritesBusyFilter`, which `TeamsController`
applies with `@UseFilters`). The database refuses a second open membership of the same
person in a team (`team_membership_no_overlap`), which becomes the 409.

## Tests

Vitest with the SWC plugin (NestJS needs decorator metadata). Two runs:
`vitest.config.ts` runs the unit tests only, without a database, in Google
mode with placeholder values; `vitest.integration.config.ts` runs unit and
integration tests against a real Postgres (`DATABASE_URL`, read from the
root `.env` when present) and is the workspace's coverage gate: `src/**`
except `main.ts` and `rotate-master-key.ts`, 80 % floor on lines, functions,
branches and statements. Representative suites in `apps/api/test/`:

- `config/env.test.ts`, `config/resolve-web-dist.test.ts`: env parsing and
  web-dist resolution.
- `health.e2e.test.ts`: the health payload, and `/api/docs-json` off by
  default.
- `security-headers.e2e.test.ts`, `validation.e2e.test.ts`,
  `logger-levels.e2e.test.ts`: the pipeline guarantees above.
- `web-serving.e2e.test.ts`: SPA fallback, `/api` never falling back, and
  the dot-segment path case.
- `rights/rights-matrix.integration.test.ts`: **the rights matrix** of lot
  5, against a real Postgres: actor (current, previous, other manager,
  N+2, account with no person) × person route, then reader × sharing for
  archived 1:1 notes. Each row is named `actor × route → outcome`; a new
  route on people or teams adds its rows here. The team rows use the same
  actors: `current` owns the team, so N+2 and the member's previous
  manager are the cases to watch.
- `people/people.integration.test.ts`: what the person routes do
  (validation, conflicts, handover refusals).
- `teams/teams.integration.test.ts`: what the team routes do (validation,
  membership history, the handed-over member, no wait on the people lock,
  503 on a held attachment).
- `people/people-import.integration.test.ts`: the CSV import route (scope,
  line codes, size and row bounds, 415, Origin, busy lock).
- `crypto/*.integration.test.ts`: key creation (once, no key material
  returned, 501 without a master key, 503 after a master key change),
  startup refusal under a mismatched master key, rotation and its resume.
- `modules/modules.integration.test.ts`: an enabled module's routes behind
  the session, its own schema, a database client Postgres refuses core reads,
  404 once disabled with its rows kept, and startup refused for an
  unregistered name.
