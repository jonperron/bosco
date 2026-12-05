---
type: workflow
title: Behaviour baseline
description: The committed outputs that pin what the backend does (OpenAPI contract, schema dump of a fresh install, GDPR export of a demo person), how CI catches drift, and how to regenerate them after an intended change.
tags: [workflow, testing, baseline, openapi, schema, gdpr]
sources:
  - resource: repo://apps/api/test/baseline/baseline.integration.test.ts
  - resource: repo://crates/bosco-api/src/bin/openapi.rs
  - resource: repo://package.json
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T17:14:03.461Z
generated: { by: "claude-code", at: "2026-12-05T17:14:03.461Z" }
---

# Behaviour baseline

Three committed files pin what the backend produces. A rewrite of the backend (the Rust
migration plan, lot R0) must reproduce them exactly for every ported route, and any other
change that moves them shows up as a reviewable diff.

| File | What it holds | Checked by |
| --- | --- | --- |
| `apps/api/openapi.json` | The OpenAPI 3.1.0 document of every route, written by Rust (`cargo run -p bosco-api --bin openapi`), every registered module enabled, keys sorted | `pnpm openapi:check` (CI quality job) |
| `baseline/schema.sql` | `pg_dump --schema-only` of a database built from empty: core migrations, demo seed, then every registered module set up as at API start | `pnpm test:integration` (CI integration job) |
| `baseline/gdpr-export-demo.json` | `GET /api/people/<id>/export` of seed person 4 (one closed manager attachment) in local mode | `pnpm test:integration` (CI integration job) |

## How drift is detected

`apps/api/test/baseline/baseline.integration.test.ts` rebuilds the database in a throwaway
Postgres database, dumps it and exports the person, then compares with the committed files
through Vitest's `toMatchFileSnapshot`. Any difference fails the test; under `CI` a missing
file fails too.

`pg_dump` runs in a `postgres:19` container (`docker run --network=host`), the image of
`docker-compose.yml` and of CI, so the dump format matches the server. Docker is needed to run
the integration suite, on Linux: with Docker Desktop (macOS, Windows) the container's
`localhost` is not the host's. The password reaches the container as `PGPASSWORD`, never on
the command line.

Normalised, because they change per run or per machine:

- `-- Dumped from/by` version lines and the random `\restrict` / `\unrestrict` keys;
- module role names, which carry a hash of the database name (`bosco_m_<database>_<module>`);
- the app user in owner lines (`<app user>`): owners stay, so a table moving between the app
  and a module role shows;
- timestamps written during the run (`exportedAt`, `createdAt`, `updatedAt`), replaced by
  `<timestamp of the run>`. Seed dates stay as they are.

## Limits

- The demo seed holds no module data, so the export pins the shape of each module's part
  (empty lists), not the fields of its records.
- The schema dump has no rows: the applied migration list is not in it; the migration files
  in git are the reference.

## Regenerating after an intended change

```bash
pnpm baseline:update   # builds, regenerates openapi.json from Rust, rewrites baseline/*
git diff apps/api/openapi.json baseline/
```

Needs `DATABASE_URL` (the root `.env`) pointing at a Postgres that may create databases, and
Docker. Review the diff and commit it with the change that caused it.
