---
type: data-flow
title: OpenAPI contract flow
description: How the Rust utoipa document becomes the committed apps/api/openapi.json, how CI guards it, and how packages/api-client turns it into a typed openapi-fetch client used by the web app.
tags: [openapi, contract, api-client, codegen, ci]
sources:
  - id: openwiki-source-164e2da859b5277df81c7d94
    resource: repo://.github/workflows/ci.yml
  - id: openwiki-source-ea70eb6c045047448e446296
    resource: repo://.gitignore
  - id: openwiki-source-7b95f3542ec0498e55dac15e
    resource: repo://apps/api/test/openapi-retry-after.test.ts
  - id: openwiki-source-d7d1514c78aaf154343756c2
    resource: repo://crates/bosco-api/src/bin/openapi.rs
  - id: openwiki-source-f3e1fd25fbfd3f3497fb45a3
    resource: repo://crates/bosco-api/src/openapi.rs
  - id: openwiki-source-5b54a58d1b51cd490b0e7162
    resource: repo://package.json
  - id: openwiki-source-a01dbff3e81be145d175fe58
    resource: repo://packages/api-client/package.json
  - id: openwiki-source-3b7fd30a59dbab051f8e2355
    resource: repo://packages/api-client/src/client.ts
  - id: openwiki-source-440ae1e215cb02721dda855c
    resource: repo://turbo.json
generated: { by: "claude-code", at: "2026-12-08T06:32:38.689Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-08T06:32:38.689Z
---

# OpenAPI contract flow

The API's HTTP contract is generated from code, committed, checked in CI,
and consumed by a generated typed client. No hand-written `fetch` crosses
the boundary. The Rust server (`crates/bosco-api`) is the only source of the
contract.

```text
utoipa document, OpenAPI 3.1.0      (crates/bosco-api/src/openapi.rs)
        |  cargo run -p bosco-api --bin openapi
        v
apps/api/openapi.json               (committed, key-sorted)
        |  openapi-typescript         (turbo task "generate")
        v
packages/api-client/src/gen/schema.ts  (git-ignored)
        |  openapi-fetch createClient<paths>
        v
createApiClient(baseUrl)            (used by apps/web)
```

## One document builder

`openapi::document` in `crates/bosco-api/src/openapi.rs` is the single place
the document is built; a Rust module also mounts its own document there.
It always nests every registered module under its mount point, whatever
`BOSCO_MODULES` says: `career`, `example-notes`, `surveys` (plus its public
part under `/api/public/modules/surveys`), `tasks`, `budget`, `dora` (plus
its ingest part under `/api/ingest/modules/dora`) and `feeds`.
The live `/api/docs-json` (when `API_DOCS_ENABLED=true`) and the committed
file both come from it, so they cannot drift apart.

## Generating the committed contract

`cargo run -p bosco-api --bin openapi`
(`crates/bosco-api/src/bin/openapi.rs`) writes `apps/api/openapi.json` with
object keys sorted recursively (array order preserved), every registered
module enabled, so a diff only shows real contract changes. The file is
listed in `.prettierignore` because the generator owns its formatting. It
writes to `openapi.json.partial` and renames, so an interrupted run never
leaves a truncated contract.

## Guards

- `pnpm openapi:check` runs the generator, then
  `git diff --exit-code -- apps/api/openapi.json`. A route or DTO changed
  without the contract being regenerated and committed fails it. It runs in
  the CI `quality` job (see [Development workflow](../workflows/development.md)).
- `crates/bosco-api/tests/openapi_contract.rs`: the committed file equals the
  Rust document.
- `apps/api/test/openapi-retry-after.test.ts` (Vitest unit, part of
  `pnpm test`) reads the committed file and checks that every 429
  and 503 answer declares a `Retry-After` header.

## The typed client: `@bosco/api-client`

- `generate`: `openapi-typescript ../../apps/api/openapi.json -o
  src/gen/schema.ts`. The output is git-ignored and never committed.
- `src/client.ts`: `createApiClient(baseUrl)` returns
  `createClient<paths>({ baseUrl })` from `openapi-fetch`; it also exports
  the `ApiClient` and `ApiPaths` types.
- The package ships ESM from `dist/` (`exports` points at
  `dist/index.js`), so consumers need it built.

Turborepo wires the ordering (`turbo.json`): `generate` declares
`apps/api/openapi.json` as its input and `src/gen/**` as output, and
`build`, `typecheck` and `test` all depend on `generate` and on upstream
`^build`. A fresh checkout therefore gets its client types before any
typecheck. Outside turbo, run `generate` before `typecheck`
(`packages/api-client/README.md`).

## Changing an endpoint

1. Change the handler or schema in `crates/bosco-api` (or the module crate).
2. `cargo run -p bosco-api --bin openapi` and commit
   `apps/api/openapi.json`.
3. Let turbo regenerate the client (or run
   `pnpm --filter @bosco/api-client generate`); TypeScript then flags any
   consumer in `apps/web` that no longer matches.

The contract is also the behaviour baseline the factory uses to prove what
an API change did (see [Conventions](../conventions/factory.md)).
