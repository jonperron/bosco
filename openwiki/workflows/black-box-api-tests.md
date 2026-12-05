---
type: workflow
title: Black-box API tests (URL mode)
description: The API integration suite runs in process (createApp and supertest) or, with BOSCO_API_URL set, over HTTP against a separately started server sharing its Postgres database; how to run each mode, the standalone stub issuer and the test-only BOSCO_TEST_OIDC_ISSUER override, and what URL mode skips.
tags: [workflow, testing, api, contract]
sources:
  - resource: repo://apps/api/test/api-target.ts
  - resource: repo://apps/api/test/blackbox-preflight.ts
  - resource: repo://apps/api/test/auth/throwaway-database.ts
  - resource: repo://apps/api/test/auth/stub-issuer.ts
  - resource: repo://apps/api/src/auth/test-issuer.ts
  - resource: repo://apps/api/vitest.blackbox.config.ts
  - resource: repo://apps/api/vitest.integration.config.ts
  - resource: repo://apps/api/package.json
  - resource: repo://crates/bosco-api/scripts/blackbox.mjs
  - id: openwiki-source-43f2e0b90cdd9724fa96017b
    resource: repo://apps/api/test/modules/career-one-on-ones.integration.test.ts
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---

# Black-box API tests (URL mode)

The `apps/api` integration suite freezes the wire contract (JSON shapes, status codes,
headers such as `Retry-After`, the `__Host-bosco_session` and `__Host-bosco_oidc` cookies)
so that another server implementation can be tested with the same files. It runs in two
modes.

## In-process mode (default)

`pnpm --filter @bosco/api test:integration`. Each file builds the Nest app with `createApp`
on its own throwaway database and sends requests through supertest. Files run in parallel.
This run is the coverage gate of the workspace.

## URL mode

`pnpm --filter @bosco/api test:blackbox`, with `BOSCO_API_URL` set to a running server
(`vitest.blackbox.config.ts` refuses to start without it). Nothing is built in process:

- `api(app)` (`test/api-target.ts`) sends every request to `BOSCO_API_URL`;
  `inProcess(...)` builds nothing and returns `undefined`.
- `createMigratedDatabase()` returns the server's own database (`DATABASE_URL`) instead of
  a throwaway one, and empties the data the previous file left (core tables except
  `master_key_state` and `organisation`, module tables except their migration journals).
  Fixtures keep seeding through `@bosco/db`.
- Files run one at a time (they share that database); coverage is off.

The server and the test run share the same environment for these values:

| Variable | Server | Tests |
| --- | --- | --- |
| `DATABASE_URL` | its database | the same database, seeded directly |
| `BOSCO_MASTER_KEY_FILE` | its master key | the same file (`manager-keys` reads the key) |
| `GOOGLE_AUTH_ENABLED=true`, `GOOGLE_CLIENT_SECRET` | any test values | - |
| `GOOGLE_CLIENT_ID` | `test-client-id` (the stub's client) | - |
| `BOSCO_TEST_OIDC_ISSUER` | the stub issuer, for example `http://127.0.0.1:4100` | the same value |
| `NODE_ENV=test` | required with `BOSCO_TEST_OIDC_ISSUER` | - |
| `GOOGLE_WORKSPACE_DOMAIN=example.test`, `PUBLIC_URL=http://localhost:3000` | as in `TEST_ENV` | - |
| `BOSCO_MODULES=career,example-notes`, `BOSCO_CURRENCY=CHF` | required | - |
| `ONE_ON_ONE_SHARING` | unset (off) | - |

Example, against a Nest server built in the same checkout:

```bash
pnpm build
export DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco_blackbox
export BOSCO_MASTER_KEY_FILE=/path/to/test-master-key
export BOSCO_TEST_OIDC_ISSUER=http://127.0.0.1:4100
# Stub issuer: in its own shell, before the server, kept running as long as the server.
pnpm --filter @bosco/api stub-issuer
# Server: in another shell, with the same three variables exported.
NODE_ENV=test PORT=3100 GOOGLE_AUTH_ENABLED=true GOOGLE_CLIENT_ID=test-client-id GOOGLE_CLIENT_SECRET=test \
  GOOGLE_WORKSPACE_DOMAIN=example.test PUBLIC_URL=http://localhost:3000 \
  BOSCO_MODULES=career,example-notes BOSCO_CURRENCY=CHF \
  pnpm --filter @bosco/api start
# Tests:
BOSCO_API_URL=http://localhost:3100 pnpm --filter @bosco/api test:blackbox
```

URL mode empties that database before each file, so it refuses a database whose name does
not contain `test` or `blackbox`. Before the first file, `test/blackbox-preflight.ts` signs a
session in through `DATABASE_URL` and reads `GET /api/modules`: it stops the run unless the
server accepts that session (same database) and enables exactly `career` and
`example-notes`; with `BOSCO_TEST_OIDC_ISSUER` set, it also checks that `GET /api/auth/login`
redirects to that issuer as `test-client-id`. Run the files through `test:blackbox`: a bare `vitest` run without
`BOSCO_API_URL` stays in process.

### Stub issuer and the test-only issuer override

The sign-in tests need an OpenID provider that mints the ID tokens they choose (forged,
expired, other audience, wrong domain). In process, `startStubIssuer()`
(`test/auth/stub-issuer.ts`) runs one on a free loopback port and the app is built with
`createApp({ oidcIssuer })`. In URL mode the same stub runs as its own process
(`pnpm --filter @bosco/api stub-issuer`, `node` type stripping, listening where
`BOSCO_TEST_OIDC_ISSUER` says), and the tests register each authorization code over
`POST /grants` (`connectStubIssuer`). Each start publishes a new signing key under a new
`kid`; restart the server with the stub, since a cached JWKS is refetched only after a minute.

The server reads `BOSCO_TEST_OIDC_ISSUER` outside its env schema (`src/auth/test-issuer.ts`,
called from `main.ts`): it is not in `.env.example` nor in any install guide. Unset, the issuer
is Google. Set, the server refuses to start unless all of these hold:

- `NODE_ENV` is exactly `test` (an allow-list: the Docker image sets `production`, and an
  install that leaves it unset is refused too);
- `GOOGLE_AUTH_ENABLED` is true (local mode has no issuer, a set-but-unused value is refused);
- the value is an origin `http://127.0.0.1:<port>` or `http://[::1]:<port>`: plain HTTP, a
  loopback IP literal (no name such as `localhost`), an explicit port, no path, query or
  credentials. Only a process on the API's own host can serve it, and that process could
  already read the database and the master key.

It logs a warning naming the issuer at startup. Discovery stays lazy (first login) and is
retried after a failure, so the stub may also start after the server.

Contract for another server implementation (the Rust `bosco-api`, R4 step 2): the same name,
`BOSCO_TEST_OIDC_ISSUER`; the same accepted values and refusals as above (startup error, not
a silent fallback to Google); plain-HTTP discovery, token and JWKS requests allowed for that
issuer only; ID tokens checked exactly as for Google (signature against the issuer's JWKS,
issuer, audience = `GOOGLE_CLIENT_ID`, expiry, nonce); a JWKS refetch on an unknown `kid`.
The Rust server honours it since R4 step 2b (`crates/bosco-api/src/auth/issuer.rs`), only
when built with the `test-issuer` cargo feature (2026-12-04): release builds do not contain
the override and refuse a set `BOSCO_TEST_OIDC_ISSUER` at startup ("this build does not
support the test OIDC issuer override"). `pnpm --filter @bosco/api-rs test:blackbox -- --google`
builds with the feature, starts the stub and sets it; see
[Rust API crate](../architecture/rust-api.md).

### Cookies over plain HTTP

`__Host-` cookies carry `Secure`, and a browser would not send them over `http://`.
supertest keeps no cookie jar: the tests read `Set-Cookie` as raw headers and send
`Cookie` headers they build themselves, so the `Secure` attribute is asserted, never
enforced, and plain HTTP to `BOSCO_API_URL` works. The server does not look at the scheme
of incoming cookies.

### What URL mode skips

- Whole files, listed with their reason in `IN_PROCESS_ONLY` (`vitest.blackbox.config.ts`):
  files that talk to no server, build the app with options a running server does not take
  (local mode, no master key), mock the app module or spy on its logger, run `pg_dump` in docker on a
  database of their own (the behaviour baseline), register the test-only fixture
  module, restart the app between module configurations, or read its DI container.
- Single tests or blocks, marked `skipIf(blackBox)` with a one-line reason: two sign-in tests
  that spy on the server's own classes (logger, `AuthService`), the unreachable-issuer test
  (a second app), the `ONE_ON_ONE_SHARING` on variants, module disabled/enabled restarts, and
  calls to services from the DI container, closing the app, and `API_DOCS_ENABLED` (the
  health route's docs-on case and the Swagger UI). The other sign-in tests run in URL mode when
  `BOSCO_TEST_OIDC_ISSUER` is set, and are skipped otherwise (2026-12-03, Nest: 161 skipped
  without it, 107 with it).
- The web-serving tests (`web-serving.e2e`, the `/` row of `security-headers.e2e`) unless
  `BOSCO_BLACKBOX_WEB_DIST` names the `WEB_DIST` directory of the server under test, under a
  dot segment: they write their fixture files (`index.html`, `.secret`, `.git/config`) into
  it. In URL mode `health.e2e` expects the version of `apps/api/package.json`.
- The three `person.handed-over` scenarios (career-one-on-ones, two blocks; career-objectives,
  one) wait for the job runner to handle the event. `BOSCO_TEST_NO_JOB_WORKER` is gone: the Rust
  server runs the runner itself (R6 step 3), so they run in the Rust suite too. The runner no
  longer creates pg-boss queues.

The Rust API runs the files it already serves through
`pnpm --filter @bosco/api-rs test:blackbox`, which starts the binary with such a directory, with `BOSCO_MODULES=career,example-notes`
and `BOSCO_CURRENCY=CHF`, and runs the career files and the career export proof too;
see [Rust API crate](../architecture/rust-api.md).

A new test that needs the in-process app wraps it in `inProcess(...)` and marks itself
skipped in URL mode; `required(app)` reads the app inside such a test.
