---
type: workflow
title: Black-box API tests (URL mode)
description: The API integration suite runs in process (createApp and supertest) or, with BOSCO_API_URL set, over HTTP against a separately started server sharing its Postgres database; how to run each mode and what URL mode skips.
tags: [workflow, testing, api, contract]
sources:
  - resource: repo://apps/api/test/api-target.ts
  - resource: repo://apps/api/test/blackbox-preflight.ts
  - resource: repo://apps/api/test/auth/throwaway-database.ts
  - resource: repo://apps/api/vitest.blackbox.config.ts
  - resource: repo://apps/api/vitest.integration.config.ts
  - resource: repo://apps/api/package.json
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
| `GOOGLE_AUTH_ENABLED=true`, `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` | any test values | - |
| `GOOGLE_WORKSPACE_DOMAIN=example.test`, `PUBLIC_URL=http://localhost:3000` | as in `TEST_ENV` | - |
| `BOSCO_MODULES=career,example-notes`, `BOSCO_CURRENCY=CHF` | required | - |
| `ONE_ON_ONE_SHARING` | unset (off) | - |

Example, against a Nest server built in the same checkout:

```bash
pnpm build
export DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco_blackbox
export BOSCO_MASTER_KEY_FILE=/path/to/test-master-key
# Server: in another shell, with the same two variables exported.
PORT=3100 GOOGLE_AUTH_ENABLED=true GOOGLE_CLIENT_ID=test GOOGLE_CLIENT_SECRET=test \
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
`example-notes`. Run the files through `test:blackbox`: a bare `vitest` run without
`BOSCO_API_URL` stays in process.

### Cookies over plain HTTP

`__Host-` cookies carry `Secure`, and a browser would not send them over `http://`.
supertest keeps no cookie jar: the tests read `Set-Cookie` as raw headers and send
`Cookie` headers they build themselves, so the `Secure` attribute is asserted, never
enforced, and plain HTTP to `BOSCO_API_URL` works. The server does not look at the scheme
of incoming cookies.

### What URL mode skips

- Whole files, listed with their reason in `IN_PROCESS_ONLY` (`vitest.blackbox.config.ts`):
  files that talk to no server, build the app with options a running server does not take
  (version, web build, API docs, local mode, no master key), run `pg_dump` in docker on a
  database of their own (the behaviour baseline), register the test-only fixture
  module, restart the app between module configurations, or read its DI container.
- Single tests or blocks, marked `skipIf(blackBox)` with a one-line reason: sign-in through
  the in-process OIDC stub issuer (the server has no configurable issuer), the
  `ONE_ON_ONE_SHARING` on variants, module disabled/enabled restarts, and calls to services
  from the DI container.

A new test that needs the in-process app wraps it in `inProcess(...)` and marks itself
skipped in URL mode; `required(app)` reads the app inside such a test.
