---
type: application
title: Rust API crate (bosco-api, axum)
description: "The shipped Rust server (the Docker image since R7: distroless runtime, healthcheck subcommand, upgrade and rollback limits) and port of apps/api (migration lots R4 to R6) - steps 1 to 6 and R5: step 1 (environment validation, local and Google mode, health route, web distribution with SPA fallback, helmet-equivalent security headers, log levels), step 2a (session extractors, write limiter, error mapping, session routes), step 2b (Google OIDC sign-in: login, callback, test-only issuer override), and the OpenAPI comparison with the Nest contract, plus the people, GDPR export and erase, manager key and module routes."
tags: [api, rust, axum, configuration, security, health, openapi, migration, sessions, auth, oidc]
sources:
  - resource: repo://crates/bosco-api/Cargo.toml
  - resource: repo://crates/bosco-api/src/main.rs
  - resource: repo://crates/bosco-api/src/config.rs
  - resource: repo://crates/bosco-api/src/app.rs
  - resource: repo://crates/bosco-api/src/health.rs
  - resource: repo://crates/bosco-api/src/logging.rs
  - resource: repo://crates/bosco-api/src/openapi.rs
  - resource: repo://crates/bosco-api/src/error.rs
  - resource: repo://crates/bosco-api/src/session/mod.rs
  - resource: repo://crates/bosco-api/src/session/guard.rs
  - resource: repo://crates/bosco-api/src/session/routes.rs
  - resource: repo://crates/bosco-api/src/session/write_limit.rs
  - resource: repo://crates/bosco-api/tests/session.rs
  - resource: repo://crates/bosco-api/src/body.rs
  - resource: repo://crates/bosco-api/src/people.rs
  - resource: repo://crates/bosco-api/src/teams.rs
  - resource: repo://crates/bosco-api/tests/people_routes.rs
  - resource: repo://crates/bosco-api/src/gdpr.rs
  - resource: repo://crates/bosco-api/src/gdpr/schema.rs
  - resource: repo://apps/api/test/gdpr/person-export.integration.test.ts
  - resource: repo://deny.toml
  - resource: repo://crates/bosco-api/src/auth/mod.rs
  - resource: repo://crates/bosco-api/src/auth/oidc.rs
  - resource: repo://crates/bosco-api/src/auth/web.rs
  - resource: repo://crates/bosco-api/src/auth/issuer.rs
  - resource: repo://crates/bosco-core/src/sign_in.rs
  - resource: repo://crates/bosco-api/tests/openapi_contract.rs
  - resource: repo://crates/bosco-api/scripts/blackbox.mjs
  - resource: repo://crates/bosco-api/src/people_import.rs
  - resource: repo://crates/bosco-api/src/manager_keys.rs
  - resource: repo://crates/bosco-api/tests/manager_key_routes.rs
  - id: openwiki-source-7c7a4c4b81e392d6121624b8
    resource: repo://apps/api/src/config/env.ts
  - id: openwiki-source-1c817f67a0f0e474e11bcf9d
    resource: repo://crates/bosco-api/src/gdpr/erase.rs
  - id: openwiki-source-879a8f292a11bc42f256d676
    resource: repo://crates/bosco-api/src/healthcheck.rs
  - id: openwiki-source-5cae2828e1450cea4316aeb1
    resource: repo://crates/bosco-api/src/modules.rs
  - id: openwiki-source-e09e4d2ae43c5b77426f8649
    resource: repo://crates/bosco-api/src/serve.rs
  - id: openwiki-source-bb1ebe868e35e9e500714501
    resource: repo://Dockerfile
  - id: openwiki-source-0b2fbb001bfce963be344f52
    resource: repo://docs/install.en.md
generated: { by: "claude-code", at: "2026-12-05T12:51:12.137Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---


# Rust API crate (`bosco-api`)

`crates/bosco-api` is the axum server that replaced the NestJS API (`apps/api`) route by
route during the Rust backend migration (lots R4 to R6), and since lot R7 it is the shipped
server: the Docker image runs this binary alone (see "Docker image and healthcheck" below).
`apps/api` stays in the repository as the legacy stack an install can roll back to. The
binary keeps the wire contract of Nest: same `.env` variables and messages, same JSON
bodies, status codes and headers. Each step was proven by running the Nest black-box files
against the Rust binary, and the Playwright e2e still runs both servers behind a test-only
proxy (see below).

Step 1 covers the configuration, the health route, the web distribution, the security
headers and the log levels. Step 2a adds the database connection (migrated at startup, as
Nest does), the session extractors, the write limiter, the error mapping and the session
routes. Step 2b adds Google sign-in (`GET /api/auth/login`, `GET /api/auth/callback`), on
the same pool. Later steps add the people and team routes, the people import and handover,
the GDPR export (R4 step 6), the manager key routes, the module routes and the ported
modules (R5 steps 1, 2 and 4) and the GDPR erasure (R5 step 3); the sections below cover
each. `serve` also runs the job runner and the daily retention purge (R6 step 3, below).

## Layout

| File | Role | Nest counterpart |
| --- | --- | --- |
| `src/main.rs` | Composition root: reads `.env` and the process environment, builds the app, listens, stops on Ctrl-C or SIGTERM | `src/main.ts` |
| `src/config.rs` | `ENV_KEYS`, `GOOGLE_KEYS`, `validate_env`, `load_env_from` | `src/config/env.ts` |
| `src/app.rs` | Router, security headers, web distribution and SPA fallback, Nest-style 404 | `src/app.factory.ts`, `src/config/web-dist.ts` |
| `src/health.rs` | `GET /api/health` and its schema | `src/health/` |
| `src/logging.rs` | Log levels | `logger: ['error', 'warn', 'log']` in `createApp` |
| `src/error.rs` | `ApiError`: Nest's statuses and bodies, one exhaustive `IntoResponse` match | Nest's built-in exceptions |
| `src/session/` | `SignedIn` and `Manager` extractors, `GoogleModeOnly`, cookie and origin checks, `WriteLimiter`, the session routes | `src/auth/session.guard.ts`, `write-limit.ts`, `auth.controller.ts`, `src/rights/manager.guard.ts` |
| `src/auth/mod.rs` | Login and callback handlers, domain check, display-name fallback | `src/auth/auth.controller.ts`, `auth.service.ts` |
| `src/auth/oidc.rs` | Discovery, authorization URL, code grant, ID token checks | `openid-client` calls of `AuthService` |
| `src/auth/web.rs` | Cookies, transaction cookie content, redirects as Express writes them | `COOKIE_BASE`, `readCookie`, `toDisplayName` |
| `src/auth/issuer.rs` | `BOSCO_TEST_OIDC_ISSUER` guard | `src/auth/test-issuer.ts` |
| `src/body.rs` | `JsonFields` (Express's JSON parser), class-validator's whitelist and field messages, `ParseUUIDPipe` | `ValidationPipe`, body-parser, `ParseUUIDPipe` |
| `src/people.rs`, `src/teams.rs` | People CRUD and team routes on the contract services | `src/people/people.controller.ts`, `src/teams/teams.controller.ts` |
| `src/gdpr.rs`, `src/gdpr/schema.rs` | `GET /api/people/{id}/export` and its OpenAPI schemas | `src/gdpr/person-export.controller.ts`, `person-export.dto.ts` |
| `src/gdpr/erase.rs` | `DELETE /api/people/{id}`: the 1:1 note handover, every module's erase hook, then the core rows, under the people lock | `src/gdpr/person-erase.controller.ts`, `person-erase.service.ts` |
| `src/people_import.rs` | `POST /api/people/import` and `POST /api/people/{id}/handover` | `src/people/people.controller.ts` |
| `src/manager_keys.rs` | The signed-in manager's own key: whether it exists, and its one-time creation | `ManagerKeysController` |
| `src/modules.rs` | The fixed module registry, `BOSCO_MODULES` resolution, startup checks, `GET /api/modules`, enabled modules' routes under `/api/modules/<name>` | `src/modules/registry.ts`, `modules.module.ts`, `modules.controller.ts` |
| `src/public_modules.rs` | Token-scoped public routes of modules with the `public` right under `/api/public/modules/<name>/` (see [Module framework](modules.md)); tests in `tests/public_routes/` | none |
| `src/serve.rs` | HTTP/1 server with the header read timeout and graceful shutdown | `app.listen` |
| `src/openapi.rs` | utoipa document (OpenAPI 3.1.0), the source of the contract; served at `/api/docs-json` when `API_DOCS_ENABLED` is on | `src/openapi.ts` (now only a subset of it) |
| `src/bin/openapi.rs` | `cargo run -p bosco-api --bin openapi` writes `apps/api/openapi.json` | `generate-openapi.mjs` (removed) |
| `tests/openapi_contract.rs` | The committed `apps/api/openapi.json` equals the Rust document | `pnpm openapi:check` |

## Configuration

`validate_env` is a line-by-line port of `validateEnv`: every variable of `ENV_KEYS` is
checked, every issue is collected in the Nest order and with the Nest wording, and the
binary logs each one at `ERROR` and exits with status 1. Unit tests in
`src/config/tests.rs` hold one accepted and one refused case per rule.

- Local mode (`GOOGLE_AUTH_ENABLED` unset or `false`): `HOST` defaults to `127.0.0.1` and
  only `127.0.0.1` or `::1` are accepted; a Google variable set anyway is refused.
- Google mode: the four `GOOGLE_KEYS` are required, `PUBLIC_URL` must be an https origin
  (http only on `localhost`, `127.0.0.1`, `[::1]`), the domain is lowercased; `HOST` unset
  listens on every interface (IPv6 first, IPv4 when the machine has no IPv6, as Node does).
- Outbound mail (Rust only, no Nest equivalent): `SMTP_URL` and `SMTP_FROM` go together;
  `SMTP_URL` must use TLS (`smtps://`, or `smtp://...?tls=required`; plain `smtp://` only
  to a loopback host), and no message repeats it (it holds the password). Startup then
  refuses an enabled module that declares the `mail` right while they are unset
  (`modules::assert_module_mail`). A manager is capped at 100 mail attempts per hour
  (`MAIL_LIMIT_PER_HOUR`, not configurable): beyond it 429, code `mail_rate_limited`, with
  `Retry-After`. See [Module framework](modules.md).
- `.env` is read from the working directory (Nest reads `apps/api/.env`); a variable set
  in the process environment wins, a missing file is normal, and an unreadable file stops
  the start. `parse_dotenv` ports the line pattern of Node's dotenv 16: no `$VAR`
  expansion, quotes removed, `\n` expanded in double quotes only, other lines skipped.

## HTTP behaviour

- Every response carries Helmet's headers as Nest configures them (CSP without
  `upgrade-insecure-requests`, HSTS without `includeSubDomains`), and no `X-Powered-By`.
- Unmatched requests: GET and HEAD outside `/api` (any case) serve a file of the web
  distribution, else its `index.html`; a path with a dot segment, percent-encoded or not,
  never reaches a dotfile and gets `index.html` too. Everything else answers Nest's 404 body
  `{"message":"Cannot GET /x","error":"Not Found","statusCode":404}`, also for another
  method on a known path (`POST /api/health`), where axum would answer 405.
- `/api` routes ignore case and one trailing slash like Express (`/API/Health/` reaches
  `/api/health`); the 404 body keeps the target as sent. The whole path is lowercased, so a
  route with a case-sensitive parameter must revisit `normalize_api_uri`. Exception: below `/api/public/modules/<name>/` the path keeps its case (the module's own routes, as sent).
- `src/serve.rs` replaces `axum::serve`: HTTP/1 only, a 60 s header read timeout (Node's
  `headersTimeout`) and a shutdown that waits 8 s for in-flight requests, inside Docker's
  10 s stop grace; it serves with the TCP peer address, which every request carries (the public write limit keys on it, or on the right-most `X-Forwarded-For` hop when it is inside `TRUSTED_PROXIES`). Not bounded yet: slow request bodies and the number of connections.
- With `HOST` unset the wildcard is `::` with IPV6_V6ONLY off (IPv4 clients arrive as
  `::ffff:a.b.c.d`), falling back to `0.0.0.0` when IPv6 is unavailable.
- Differences from Express static, not part of the contract: no `ETag` and no
  `Cache-Control: public, max-age=0`, and a directory without a trailing slash is not
  redirected (tower-http would keep a leading `//`, a protocol-relative `Location`); it
  gets the SPA like any unknown path.
- The web distribution is `WEB_DIST` (relative to the working directory), else
  `apps/web/dist` of the checkout when it exists, else none.
- Logs: error, warn and info on; debug and trace off; no variable changes them. Colours only
  on a terminal.

## Sign-in

Same wire contract as Nest, so a login started on one server can end on the other:

- `GET /api/auth/login[?silent=1]` redirects (302) to the issuer's authorization endpoint
  with `response_type=code`, `scope=openid email profile`, PKCE S256, `state`, `nonce`
  (32 random bytes each, base64url, as `openid-client`), `hd` (a hint only) and, with
  `silent=1` alone, `prompt=none`. It sets `__Host-bosco_oidc`: base64url of
  `{"state","nonce","codeVerifier","silent"}`, `Max-Age=600; Path=/; HttpOnly; Secure;
  SameSite=Lax`. Discovery failure: back to `PUBLIC_URL/?auth_error=failed`.
- `GET /api/auth/callback` always clears the transaction cookie. Checks in `openid-client`'s
  order: one value per parameter, `iss` if sent, the state, then `error` (a silent sign-in's
  `login_required`, `interaction_required`, `consent_required` or
  `account_selection_required` lands signed out, no error), then the code. The code grant
  uses `client_secret_post` and the registered redirect URI. The ID token must be RS256,
  signed by a key of the issuer's JWKS (an unknown `kid` refetches it, at most once a
  minute: Google rotates keys), with `iss`, `aud` (and `azp`), `exp`/`nbf` (30 s tolerance),
  `iat`, `sub` and the nonce checked. Then `email_verified` must be the boolean `true` and
  `hd` the company domain (any case); otherwise `?auth_error=denied` (silent: signed out).
- `bosco_core::sign_in` creates the account at first login (or updates it), purges
  expired sessions, ends the browser's previous session, and opens a new one: the same
  `core.session` row as Nest (`sha256(token)` hex), cookie `__Host-bosco_session` with
  `Max-Age=3600`. An email or person held by another account is `denied`; a database or
  people-lock failure is `failed`.
- `openidconnect` does discovery, the authorization URL and the JWKS keys; the claims are
  checked on the raw JSON because its typed claims reject a token whose `email_verified` or
  `name` has another type, where Nest denies it or falls back to the email.
- Every request to the issuer has a 5 s connect and 10 s total timeout, follows no
  redirect, and must be https unless the issuer is the test stub. TLS roots: the system
  store (`rustls-tls-native-roots`).
- Logs name the failure kind only (`Sign-in failed: TokenRequest`), never a token, claim or
  driver message.
- Local mode: both routes answer Nest's guard 404 `{"message":"Not Found","statusCode":404}`.
- `BOSCO_TEST_OIDC_ISSUER` follows the contract of
  [black-box API tests](../workflows/black-box-api-tests.md): read with the other variables
  (`.env` included, as Nest's dotenv), refused at startup unless `NODE_ENV` is exactly
  `test`, Google mode is on and the value is `http://127.0.0.1:<port>` or
  `http://[::1]:<port>`; a warning names the issuer at startup. The override is compiled
  only with the `test-issuer` cargo feature (off by default, so release builds and the Docker
  image lack it); without it, a set value stops the startup with "this build does not support
  the test OIDC issuer override". `cargo test -p bosco-api` (the CI rust job) runs the
  refusal tests; the crate's `pnpm test` and `pnpm lint` (turbo) also run the lib tests and
  clippy with `--features test-issuer`, which cover the guard.

## Sessions (step 2a)

`bosco-api` reaches the database only through `bosco-core` (migrator, `accounts`, `sessions`,
`sign_in`, `local_rights`) and `bosco-contract` (pool, `RightsService`); `deny.toml` bans a
direct `bosco-db` dependency (`wrappers = ["bosco-contract", "bosco-core"]`), see
[bosco-core](rust-core.md). `main` connects, migrates and, in local mode, creates the
local manager (`local_manager_identity()`) before it listens; the result is an `AuthState`.

- `SignedIn` (Nest's `SessionGuard`). Google mode: a write (anything but GET, HEAD, OPTIONS)
  needs `Origin` equal to `PUBLIC_URL`, else 403; then the `__Host-bosco_session` cookie,
  read like Nest's `readCookie` (first match, strict `decodeURIComponent`), must name a
  session younger than `SESSION_LIFETIME_SECONDS`, else 401. Local mode reads no cookie:
  the request must come from the app's own loopback origin (Host a loopback name as the
  WHATWG URL parser reads it, Origin absent or `http://<Host>`, no `Sec-Fetch-Site:
  cross-site`, no `X-Forwarded-For`, `Forwarded` or `Via`), else 403. A repeated Origin is
  refused (Node would join it into a value that matches nothing).
- Then the write limit: 60 writes per account per 60 s window (monotonic clock, keyed by
  account id), 429 with `Retry-After` in whole seconds rounded up; reads are never counted.
  In memory, one instance per install.
- `Manager` (Nest's `ManagerGuard`): `SignedIn`, then 403 "This account is linked to no
  person." for an unlinked account, then the `ManagerContext` from `RightsService`:
  `manager_for_session(token)` in Google mode, `local_manager()` in local mode.
- `GoogleModeOnly`: 404 in local mode before any other check (logout routes).
- Errors: `ApiError` maps `RightsError` exhaustively; database, session and account
  failures are logged by kind (no row values) and answer Nest's plain 500
  `{"message":"Internal server error","statusCode":500}`.
- Routes: `GET /api/auth/me` (`MeResponse`), `POST /api/auth/logout` (Origin check, deletes
  the cookie's session if any, 204), `POST /api/auth/logout-everywhere` (behind `SignedIn`,
  deletes every session of the account, 204). Both logouts clear the cookie with Express's
  `clearCookie` flags: `Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; Secure;
  SameSite=Lax`.
- A route's own 404 is kept; only a path or method no route knows gets the
  `Cannot <METHOD> <path>` body.

`tests/session.rs` runs these against a throwaway database on the compose Postgres
(dropped without FORCE), in both modes; turbo's `pnpm test` leaves it out (no database):

```bash
DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco cargo test -p bosco-api --test session
```

## People and teams (step 4, part 1)

`GET`/`POST /api/people`, `GET`/`PATCH /api/people/{id}` and every `/api/teams` route
(`GET`/`POST`, `GET`/`PATCH /{id}`, `POST /{id}/members`, `DELETE /{id}/members/{personId}`)
run on `PeopleService` and `TeamsService` of `bosco-contract`. The CSV import and the handover
are part 2 (below); `DELETE /api/people/{id}` (erasure) came with R5 step 3, see GDPR export
below.

- Every handler takes `Manager` first (Origin, session, write limit, linked account), then
  parses the path ids, then the body, then asks `RightsService` for its proof, as Nest's guards,
  pipes and service run. A team route asks `manager_of` before `managed`. The rights core's
  `NotFound` becomes the route's own 404 message: "not managed" on the people routes and on add
  member, "no current member" on end membership, "no team" from `manager_of`.
- `ApiError` maps `PeopleError` and `TeamsError` exhaustively, per the table of
  [the people contract](rust-contract-people.md): 404 and 409 as `{ message, error,
  statusCode }`, 413, 422 and 503 as coded bodies, 503 with `Retry-After: 5`.
- Bodies (`src/body.rs`): only `application/json` is parsed (anything else is `{}`, as
  Express), up to 100 KiB (413 `payload_too_large`), an object or array at the top level. Each
  DTO lists every message class-validator would, in its order: unknown fields first ("property X
  should not exist", order sent), then each field's rules bottom-up, one message for two failed
  `@Matches`; `null` is validated on update. Path ids accept any 8-4-4-4-12 hex (`ParseUUIDPipe`);
  `personId` in a body also needs a version 1 to 8 and the RFC variant, or nil or max (`@IsUUID`).
- `startedAt` is written as `Date#toISOString` (UTC, milliseconds).
- Known differences, not in the contract: malformed JSON answers `{"message":"Bad Request",
  "statusCode":400}`, not V8's parse message; the session check runs before the body is parsed
  (Nest parses first, so a malformed body without a session is 400 there, 401 here); a non-UTF-8
  charset is 400 (Nest 415) and a compressed body is not inflated.

`tests/people_routes.rs` holds the HTTP-only cases on a throwaway database: 401, 403 Origin, mass
assignment, null field, malformed ids and JSON, the body bound, and one pass over every route.

## People import and handover (step 4, routes part 2)

`src/people_import.rs` serves `POST /api/people/import` and `POST /api/people/{id}/handover`
on `bosco-contract`'s `PeopleService`, with the error table of
[people in Rust](rust-contract-people.md). Each reads its body before the session, as Nest's
body parsers run before its guards:

- Import: a `text/csv` body (any case, `charset` UTF-8 or absent) up to
  `PEOPLE_CSV_MAX_BYTES`, else 413 `{ statusCode, code: "payload_too_large" }` (declared
  length first, then while reading). Another charset or a `Content-Encoding` answers 415
  `unsupported_media_type` (shortcut: body-parser also decodes other charsets and inflates
  gzip). Bytes decode as iconv-lite does (invalid bytes replaced, BOM dropped). Then
  `Manager`, then 415 for any other type or no body, then the import: 200
  `{ created, updated }`, 422 with the problems, 503 with `Retry-After: 5` when busy or timed
  out (the advisory lock `bosco.people_import` is taken in `bosco-db`).
- Handover: a JSON body up to `JSON_BODY_LIMIT` (413 past it), read before the session
  with the import's `read_body` (so a non-UTF-8 charset or a `Content-Encoding` is 415, as
  Nest), then parsed and validated with `src/body.rs`'s helpers, as the CRUD routes: an
  invalid JSON or a top-level scalar answers `MalformedJson`'s 400. Then `Manager`, then
  `path_uuid` (400 "Validation failed (uuid is expected)"), then `HandoverBody` through
  `JsonFields::unknown` and `email_field` (unknown properties first, then max length, ASCII,
  email), then 404 unless the caller manages the person, then the handover and the
  `person.handed-over` event in one transaction, 204. `AppOptions::modules`
  (`BOSCO_MODULES`) picks the queues.
- Both bodies must arrive within 300 s (Node's `requestTimeout`), else 408: they are read
  before the session.

## GDPR export (step 6)

`GET /api/people/{id}/export` (Nest's `PersonExportController`), behind `Manager`, then the
id checked by `src/body.rs`'s `path_uuid` (8-4-4-4-12 hex digits, any version; 400 `Validation
failed (uuid is expected)`; guards first, so 401/403 come before the 400), then
`GdprSubject::resolve` (404 through `PeopleError::NotManaged`: "No such person among the people you manage.",
`error: "Not Found"`), then
`GdprService::export`, which writes the `export` audit entry before answering. Headers:
`Content-Disposition: attachment; filename="bosco-person-export.json"` and
`Cache-Control: no-store`. `GdprError` maps through one exhaustive match: `NotManaged` 404,
everything else (the erase-only variants cannot come from an export) a logged 500 with
`code()` only. The module step adds each registered module's section under `modules` (career's, example-notes').
The erase route (`DELETE /api/people/{id}`, `src/gdpr/erase.rs`, lot R5 step 3) runs
`bosco_core::erase_person` with `ErasureModules` (every registered module, enabled or not,
built by `EnabledModules::new`) as the module step; `EnabledModules::names_only` mounts no
erase route. Career is Rust since step 4c, so the erasure no longer refuses for modules Nest serves. See
[GDPR core in Rust](rust-contract-gdpr.md).

## Manager key routes

`src/manager_keys.rs` serves Nest's `ManagerKeysController`: `GET /api/manager-key`
(`{ hasKey, encryptionAvailable }`) and `POST /api/manager-key` (204, no body), both behind
`Manager` (so the write limiter applies to the POST). `build_app` builds one
`bosco_core::manager_keys(pool, master_key)` and hands it to the routes as an `Extension`;
`AppOptions::master_key` is what `main.rs` got from `bosco_core::load_master_key` after the
migrations (no `BOSCO_MASTER_KEY_FILE`: `None`, status says `encryptionAvailable: false` and
creation answers 501; an unreadable file or a key that is not the stored fingerprint refuses
startup). `KeyError` maps through one exhaustive match in `error.rs`, per the table of
[manager keys in Rust](rust-contract-keys.md); the 503 arm is Nest's `MasterKeyStateFilter`
(body `{ statusCode, code, message }`, `Retry-After: 5`, mismatch logged as an error once per
process then as a warning). `tests/manager_key_routes.rs` covers the no-key 501, which the
black-box files cannot (their server has a key file).

The response body is `bosco_contract::PersonExport`; `src/gdpr/schema.rs` holds schema-only
types (`as = ExportedPerson`, ...) that describe it, with `account` built by hand (`allOf`
around the `ExportedAccount` reference, nullable) and `modules` a free-form object.

## Run it

```bash
cargo run -p bosco-api                      # reads ./.env; DATABASE_URL is required
DATABASE_URL=postgres://x@localhost/bosco PORT=3100 WEB_DIST=apps/web/dist cargo run -p bosco-api
```

## OpenAPI contract

Rust is the source of the contract (user decision, 2026-12-05). `cargo test -p bosco-api
--test openapi_contract` checks that `apps/api/openapi.json` is the Rust document;
`apps/api/test/openapi-nest-subset.test.ts` checks the other direction: everything Nest's
document has (paths, schemas, other component and top-level fields) is identical in the
committed file, except the `openapi` version (`3.0.0` in Nest, `3.1.0` from utoipa). Paths
only Rust serves are allowed. `openapi.rs` still adds `parameters: []` to every operation
and an empty response `description`, which utoipa drops, and writes a nullable type as
3.0's `nullable: true`, so Nest stays a subset. `MeResponse` builds its `mode` (`allOf`
around the `AuthMode` reference) and `personId` schemas by hand, and the `Retry-After`
header is a plain `integer`.

## Black-box files against Rust

```bash
pnpm --filter @bosco/api-rs test:blackbox             # local mode
DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
  pnpm --filter @bosco/api-rs test:blackbox -- --google # Google mode, sign-in tests too
```

`scripts/blackbox.mjs` builds the binary, creates a throwaway `bosco_blackbox_*` database
on the compose Postgres (`DATABASE_URL`, else the root `.env`; dropped without FORCE at the
end), starts the binary on it on a free loopback port with a `WEB_DIST` under a dot segment,
and runs in URL mode (`BOSCO_API_URL`, `BOSCO_BLACKBOX_WEB_DIST`, see
[black-box API tests](../workflows/black-box-api-tests.md)):
`test/health.e2e.test.ts`, `test/security-headers.e2e.test.ts` and
`test/web-serving.e2e.test.ts`. It sets `BOSCO_MODULES=career,example-notes` and `BOSCO_CURRENCY=CHF`,
and runs the six career files plus
`test/gdpr/career-export.integration.test.ts` and `test/jobs/job-schedule.integration.test.ts`. The
three `person.handed-over` scenarios run too, since the server runs the job runner; the runner
creates no pg-boss queues. It builds the binary with `--features test-issuer`; with
`--google`, it also starts the standalone stub issuer
on a free loopback port, starts the server with `NODE_ENV=test` and `BOSCO_TEST_OIDC_ISSUER`,
and runs the whole `test/auth/auth.integration.test.ts`, then
`test/crypto/manager-keys.integration.test.ts`, `test/gdpr/person-export.integration.test.ts`,
`test/people/people.integration.test.ts`, `test/people/people-import.integration.test.ts` and
`test/teams/teams.integration.test.ts` (their fixture signs in with session cookies). The
server and vitest share a throwaway `BOSCO_MASTER_KEY_FILE` (32 random bytes, base64) in the
scratch directory, so the manager-key file checks what the server stored. The Rust server
serves career and example-notes: in URL mode the export file skips its two fixture-module tests
and expects the career and example-notes sections instead of `{}`. The TS workspaces must be built first
(`pnpm exec turbo run build --filter='@bosco/api^...'`). `local-mode.integration.test.ts`
needs the in-process app; `tests/session.rs` holds its Rust counterpart. URL mode skips three tests that need in-process options
(closing the app, `API_DOCS_ENABLED`, the Swagger UI). `logger-levels` and `validation`
read Nest internals or mount a test-only controller: their Rust counterparts are the unit
tests of `src/logging.rs` and, for request bodies, the steps that add body routes.

## Job runner and daily purge (R6 step 3)

`bosco-api serve` runs the job runner over `bosco_jobs`: the enabled modules' events and jobs,
and the core's daily `retention-purge` at 03:00 UTC (one schedule row whatever the instance
count, ticked about once a minute). Unlike pg-boss, a daily run missed while every instance was
down runs once at the next start, then at the next 03:00 UTC. Graceful shutdown stops claiming
and waits up to 10 s for the running job. The daily job runs the retention purge, then deletes
finished job rows older than `JOB_RETENTION_DAYS`; pending jobs are kept.

## Docker image and healthcheck (R7)

The root `Dockerfile` builds one image: a Node stage builds only the web app, a Rust stage
builds `bosco-api` in release mode with `SQLX_OFFLINE=true` against the committed `.sqlx/`
cache (no dev-dependencies, so no fixture module, and no `test-issuer` feature), and the
runtime stage is `gcr.io/distroless/cc-debian12:nonroot`: no shell, no package manager, no
Node. It copies the binary to `/usr/local/bin/bosco-api` and the web app to `/app/web`
(`WEB_DIST`), runs as uid 1000 (the documented owner of the master key file), and exposes
3000. Base images are pinned by digest, and a toolchain bump that does not move
`RUST_IMAGE` fails the build.

The entrypoint is the binary itself. With no arguments it serves; `rotate-master-key ...`
and `healthcheck` are its other commands, dispatched in `main.rs` before logging and the
runtime start. `healthcheck` (`src/healthcheck.rs`) replaces the Node one-liner of the
previous image: it GETs `/api/health` on `HOST` and `PORT` from the process environment
(trimmed; blank means `127.0.0.1` and `3000`; an IPv6 literal goes in brackets; `0.0.0.0`
and `::` are kept, they reach the local listener on Linux), with a 4 s timeout (below the
image's 5 s `HEALTHCHECK --timeout`), no proxy and no redirects, and exits 0 on a 2xx, 1
otherwise. The image's `HEALTHCHECK` runs it every 10 s after a 60 s start period.

Upgrade and rollback are in `docs/install.en.md`: upgrading from the Node image needs no
`.env` change; the first start on a database Nest migrated records Drizzle's journal as
applied without rerunning it; the old `pgboss` schema stays unused and its pending jobs are
not copied. Rolling back means redeploying the previous Nest image, with limits: jobs queued
in `bosco_jobs` are invisible to Nest, a database the Rust image created from empty cannot
roll back, and only the Nest build that last migrated the database is safe.

## Playwright e2e in mixed-running mode

`E2E_BACKEND=rust pnpm test:e2e` (after `cargo build --locked -p bosco-api`, with
`SQLX_OFFLINE=true` when `DATABASE_URL` points to an unmigrated database) runs the Playwright
specs against both APIs at once. For each project (local, google) it starts Nest, then the
Rust API, on internal ports (`E2E_PORT`+2 to +5) over the same database and env, then a
test-only `node:http` proxy (`apps/web/e2e/mixed-proxy.ts`) on the public port. Nest goes
first, then Rust (both migrate at startup, Rust under an advisory lock). The proxy's `API_ROUTES`
table sends ported routes (health, auth, manager-key, modules and career, people with import,
export, handover and erasure, teams) and everything outside `/api` to Rust, and the rest
of `/api` (docs) to Nest; moving a prefix is a one-line change. CI's
`e2e` job runs it after the Node run.
