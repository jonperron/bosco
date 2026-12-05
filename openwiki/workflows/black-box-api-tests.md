---
type: workflow
title: Black-box API tests
description: The API integration suite in apps/api/test runs over HTTP against the Rust bosco-api binary on a throwaway database; how scripts/blackbox.mjs builds and starts it with the standalone stub issuer, what the suite needs, and how to run it.
tags: [workflow, testing, api, contract]
sources:
  - resource: repo://apps/api/package.json
  - resource: repo://apps/api/scripts/blackbox.mjs
  - resource: repo://apps/api/test/api-target.ts
  - resource: repo://apps/api/test/blackbox-preflight.ts
  - resource: repo://apps/api/vitest.integration.config.ts
  - id: openwiki-source-43f2e0b90cdd9724fa96017b
    resource: repo://apps/api/test/modules/career-one-on-ones.integration.test.ts
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T14:41:10.814Z
generated: { by: "claude-code", at: "2026-12-05T14:41:10.814Z" }
---

# Black-box API tests

`apps/api` (`@bosco/api`) no longer holds a server: the Nest backend was
removed in PR #159. What is left is the committed `openapi.json` and the
integration suite under `apps/api/test`, which always runs over HTTP against
the Rust binary (`crates/bosco-api`, see [Rust API crate](../architecture/rust-api.md)).

## Running it

```bash
docker compose up -d postgres            # the compose Postgres, DATABASE_URL in .env
pnpm --filter @bosco/api test:integration                 # whole suite
pnpm --filter @bosco/api test:integration -- test/teams   # some files
```

`pnpm test:integration` at the root runs the same through turbo. The CI
integration job runs it.

## What the runner does

`apps/api/scripts/blackbox.mjs`:

1. reads `DATABASE_URL` (or the root `.env`) and refuses to start without it;
2. builds the binary with `cargo build --locked -p bosco-api --features
   test-issuer` (`SQLX_OFFLINE=true` unless set, so sqlx checks its queries
   against the committed `.sqlx/` cache);
3. creates a throwaway database `bosco_blackbox_<random>` on the same
   Postgres, a scratch `WEB_DIST` and a random `BOSCO_MASTER_KEY_FILE`;
4. starts the standalone stub issuer (`test/auth/stub-issuer.ts`, also
   `pnpm --filter @bosco/api stub-issuer`) on a free loopback port, then the
   server in Google mode with `NODE_ENV=test`, `BOSCO_TEST_OIDC_ISSUER`
   pointing at the stub, `BOSCO_MODULES=career,example-notes` and
   `BOSCO_CURRENCY=CHF`;
5. runs vitest with `vitest.integration.config.ts`, passing `BOSCO_API_URL`,
   `DATABASE_URL` and the issuer through; extra arguments go to vitest
   (files, `--update` for the baseline);
6. stops both processes and drops the throwaway database.

`BOSCO_TEST_OIDC_ISSUER` is compiled in only with the `test-issuer` feature
and refused at startup unless `NODE_ENV` is exactly `test`.

## The suite

- `vitest.integration.config.ts` refuses to load without `BOSCO_API_URL`,
  includes `test/**/*.integration.test.ts` and `test/**/*.e2e.test.ts`, runs
  `test/blackbox-preflight.ts` first, and runs files one at a time (they
  share one database). Coverage is off: the code under test runs in another
  process.
- `test/api-target.ts` sends every request to `BOSCO_API_URL`. Sign-in tests
  need `BOSCO_TEST_OIDC_ISSUER` and the web-serving tests need
  `BOSCO_BLACKBOX_WEB_DIST`; each is skipped when its variable is unset.
- Files cover auth, crypto (manager keys), GDPR export, people and import,
  teams, rights matrix, the career module routes, the job schedule, the
  behaviour baseline (`test/baseline`, see [Behaviour
  baseline](behaviour-baseline.md)) and plain HTTP behaviour (health,
  security headers, web serving). Fixtures seed the shared database with
  `@bosco/db` helpers and `@bosco/crypto`.
- The `person.handed-over` scenarios run too: the server runs the job runner.
- `pnpm --filter @bosco/api test` runs the Vitest unit tests that need no
  server (`vitest.config.ts`), such as the `Retry-After` check on the
  committed contract.
