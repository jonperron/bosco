---
type: application
title: Rust API crate (bosco-api, axum)
description: The Rust port of apps/api (migration lot R4), step 1 - environment validation, local and Google mode, health route, web distribution with SPA fallback, helmet-equivalent security headers, log levels, and the OpenAPI comparison with the Nest contract.
tags: [api, rust, axum, configuration, security, health, openapi, migration]
sources:
  - resource: repo://crates/bosco-api/Cargo.toml
  - resource: repo://crates/bosco-api/src/main.rs
  - resource: repo://crates/bosco-api/src/config.rs
  - resource: repo://crates/bosco-api/src/app.rs
  - resource: repo://crates/bosco-api/src/health.rs
  - resource: repo://crates/bosco-api/src/logging.rs
  - resource: repo://crates/bosco-api/src/openapi.rs
  - resource: repo://crates/bosco-api/tests/openapi_contract.rs
  - resource: repo://crates/bosco-api/scripts/blackbox.mjs
---

# Rust API crate (`bosco-api`)

`crates/bosco-api` is the axum server that replaces the NestJS API (`apps/api`) route by route
during the Rust backend migration, lot R4. It keeps the wire contract of Nest: same `.env`
variables and messages, same JSON bodies, status codes and headers. Nothing is deployed yet,
so there is no proxy in front of both servers: each step is proven by running the Nest
black-box files against the Rust binary.

Step 1 (this crate today) covers the configuration, the health route, the web distribution,
the security headers and the log levels. It opens no database connection and runs no
migration: those, sign-in and every other route come in the next steps.

## Layout

| File | Role | Nest counterpart |
| --- | --- | --- |
| `src/main.rs` | Composition root: reads `.env` and the process environment, builds the app, listens, stops on Ctrl-C or SIGTERM | `src/main.ts` |
| `src/config.rs` | `ENV_KEYS`, `GOOGLE_KEYS`, `validate_env`, `load_env_from` | `src/config/env.ts` |
| `src/app.rs` | Router, security headers, web distribution and SPA fallback, Nest-style 404 | `src/app.factory.ts`, `src/config/web-dist.ts` |
| `src/health.rs` | `GET /api/health` and its schema | `src/health/` |
| `src/logging.rs` | Log levels | `logger: ['error', 'warn', 'log']` in `createApp` |
| `src/openapi.rs` | utoipa document (OpenAPI 3.1), served at `/api/docs-json` when `API_DOCS_ENABLED` is on | `src/openapi.ts` |
| `tests/openapi_contract.rs` | Compares that document with `apps/api/openapi.json` | `pnpm openapi:check` |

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
  route with a case-sensitive parameter must revisit `normalize_api_uri`.
- `src/serve.rs` replaces `axum::serve`: HTTP/1 only, a 60 s header read timeout (Node's
  `headersTimeout`) and a shutdown that waits 8 s for in-flight requests, inside Docker's
  10 s stop grace. Not bounded yet: slow request bodies and the number of connections.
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

## Not yet ported

Before any route that reads data or signs in: the local-mode guards of the Nest
`SessionGuard` (exact `Host` and `Origin`, refusal of `X-Forwarded-For`, `Forwarded`,
`Via`), and connection timeouts (`axum::serve` sets no header-read timeout, where Node closes
a request whose headers take more than 60 s).

## Run it

```bash
cargo run -p bosco-api                      # reads ./.env; DATABASE_URL is required
DATABASE_URL=postgres://x@localhost/bosco PORT=3100 WEB_DIST=apps/web/dist cargo run -p bosco-api
```

## OpenAPI comparison

`cargo test -p bosco-api --test openapi_contract -- --nocapture` projects both documents
onto the paths the Rust API serves (plus the schemas they reference, the security schemes,
`info` and `openapi`), prints one line per JSON pointer that differs and lists the Nest
paths not yet ported. The test fails on any difference outside its `ACCEPTED` list. Today
the only accepted line is `/openapi` (`3.0.0` in Nest, `3.1.0` from utoipa, as the plan
asks). To match Nest, `openapi.rs` adds `parameters: []` to every operation and an empty
response `description`, which utoipa drops.

## Black-box files against Rust

```bash
pnpm --filter @bosco/api-rs test:blackbox             # local mode
pnpm --filter @bosco/api-rs test:blackbox -- --google # Google mode
```

`scripts/blackbox.mjs` builds the binary, starts it on a free loopback port with a
placeholder `DATABASE_URL` and a `WEB_DIST` under a dot segment, and runs in URL mode
(`BOSCO_API_URL`, `BOSCO_BLACKBOX_WEB_DIST`, see
[black-box API tests](../workflows/black-box-api-tests.md)):
`test/health.e2e.test.ts`, `test/security-headers.e2e.test.ts` and
`test/web-serving.e2e.test.ts`. URL mode skips three tests that need in-process options
(closing the app, `API_DOCS_ENABLED`, the Swagger UI). `logger-levels` and `validation`
read Nest internals or mount a test-only controller: their Rust counterparts are the unit
tests of `src/logging.rs` and, for request bodies, the steps that add body routes.
