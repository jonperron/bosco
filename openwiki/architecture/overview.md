---
type: architecture
title: Monorepo architecture
description: Layout of the Bosco pnpm + Turborepo monorepo, its four current workspaces, how they depend on each other at build and run time, and the Turborepo task graph.
tags: [architecture, monorepo, pnpm, turborepo, typescript]
sources:
  - id: openwiki-source-99de51df25f29bfc72caf823
    resource: repo://apps/web/package.json
  - id: openwiki-source-03f6dd3375679341910a29c1
    resource: repo://apps/web/vite.config.ts
  - id: openwiki-source-a2371d6362e5db4bc834ad03
    resource: repo://CLAUDE.md
  - id: openwiki-source-4087cd7a62b8d78d3e42c6da
    resource: repo://crates/bosco-api/src/app.rs
  - id: openwiki-source-f608e1f2f930232a6d54a807
    resource: repo://crates/bosco-api/src/main.rs
  - id: openwiki-source-bb1ebe868e35e9e500714501
    resource: repo://Dockerfile
  - id: openwiki-source-2fda883e9b76745f69f487f7
    resource: repo://eslint.config.mjs
  - id: openwiki-source-5b54a58d1b51cd490b0e7162
    resource: repo://package.json
  - id: openwiki-source-5dfb476f661ea873868a4a09
    resource: repo://packages/db/package.json
  - id: openwiki-source-40275cb92c3610938f16ade3
    resource: repo://pnpm-workspace.yaml
  - id: openwiki-source-df1e4d0dc0a35c64fd0e652b
    resource: repo://tsconfig.base.json
  - id: openwiki-source-440ae1e215cb02721dda855c
    resource: repo://turbo.json
generated: { by: "claude-code", at: "2026-12-05T12:51:12.137Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---

# Monorepo architecture

Bosco is a self-hosted, Apache-2.0 tool for engineering managers. The code
on `main` is the start of the socle v0, which delivers identity, access
control, the module framework, GDPR export/deletion and packaging (no
management feature). Those socle capabilities land lot by lot; today the
repository holds an API, a web
app and the typed client that joins them. Project principles (team-level
metrics only, encrypted private notes, modules talking only through the
core contract API) are listed in `CLAUDE.md`.

## Workspaces

`pnpm-workspace.yaml` declares `apps/*`, `packages/*`, `modules/*` and `crates/*`
(the Rust crates carry a `package.json` so Turborepo runs their cargo tasks).

| Workspace | Package | What it is | Page |
| --- | --- | --- | --- |
| `apps/api` | `@bosco/api` | Legacy NestJS backend, kept for rollback (no longer in the image since R7); still writes the committed OpenAPI contract | [API application](api.md) |
| `apps/web` | `@bosco/web` | React + Vite frontend, French and English | [Web application](web.md) |
| `packages/api-client` | `@bosco/api-client` | Typed `openapi-fetch` client generated from the contract | [OpenAPI contract flow](openapi-contract.md) |
| `packages/db` | `@bosco/db` | Drizzle schema of the `core` Postgres schema, migrations, demo seed, module roles and schemas | [Core data model](data-model.md) |
| `packages/crypto` | `@bosco/crypto` | libsodium envelope encryption: per-manager data keys wrapped by the installation master key, rotation | [Encryption](encryption.md) |
| `packages/module-sdk` | `@bosco/module-sdk` | Module manifest type and the core contract API a module receives | [Module framework](modules.md) |
| `modules/fixture` | `@bosco/module-fixture` | Test-only module proving the framework; never registered in the app, TypeScript and the Rust crate `bosco-module-fixture` (dev-dependency of `bosco-api` only) | [Module framework](modules.md) |
| `modules/career` | `@bosco/module-career` | The career product module (1:1s, objectives, paths, training plan, plan builder), TypeScript and the Rust crate `bosco-module-career` | [Career module](../modules/career.md) |
| `modules/example-notes` | `@bosco/module-example-notes` | Example module (encrypted notes), TypeScript and the Rust crate `bosco-module-example-notes` | [Module framework](modules.md) |
| `crates/bosco-api` | `@bosco/api-rs` | The shipped axum server (the Docker image's entrypoint since R7): API, web app, job runner, `healthcheck` and `rotate-master-key` subcommands | [Rust API crate](rust-api.md) |
| `crates/bosco-contract` | `@bosco/contract-rs` | Rust rights, people, teams, GDPR and module contract services | [Rights core in Rust](rust-contract-rights.md) |
| `crates/bosco-core` | `@bosco/core-rs` | Core-only Rust operations (master key, local rights, sign-in, erasure, module setup) | [bosco-core](rust-core.md) |
| `crates/bosco-crypto` | `@bosco/crypto-rs` | Rust port of the envelope encryption (format v3) | [Crypto test vectors](crypto-test-vectors.md) |
| `crates/bosco-db` | `@bosco/db-rs` | sqlx access to the `core` schema and the migration runner | [Core data model](data-model.md) |

The target layout in `CLAUDE.md` (database schema, modules, guides) is
created lot by lot; only what exists on `main` is described here.

## How the pieces connect

```text
apps/api ──writes──▶ apps/api/openapi.json ──generate──▶ packages/api-client
                       (diffed against bosco-api's)          │ workspace:*
crates/bosco-api                                             ▼
   │ serves apps/web/dist (prod)                          apps/web
   └──────────── /api/* (same origin) ◀──────────────────────┘
```

- **Build time:** the web app depends on `@bosco/api-client`
  (`workspace:*`), whose types are generated from the committed contract.
- **Run time (production):** one Rust process (`bosco-api`, in a distroless
  image with no shell and no Node). It serves the built frontend and its own
  routes under `/api` on a single port, so the browser calls stay
  same-origin.
- **Run time (development):** `vite` serves the frontend and proxies
  `/api` to the API on port 3000.

## Tooling

- Node.js 24 or newer (`engines`), pnpm pinned through `packageManager`.
- Root scripts delegate to Turborepo: `build`, `lint`, `typecheck`, `test`,
  `test:e2e`, `test:integration`; `db:migrate` and `db:seed` target
  `@bosco/db`; `crypto:rotate-master-key` builds the API and runs the master
  key rotation command; `format:check` runs Prettier on the whole tree;
  `openapi:check` and `i18n:check` target one workspace each.
- Every workspace provides `build`, `lint`, `test`, `typecheck`.
- Shared TypeScript settings in `tsconfig.base.json`: strict mode,
  `noUncheckedIndexedAccess`, `NodeNext` modules, no unused locals or
  parameters. ESLint (`eslint.config.mjs`) forbids `any` and non-null
  assertions and ignores generated code and the wiki.

## Turborepo task graph

From `turbo.json`:

- `generate` (cached): input `apps/api/openapi.json`, output `src/gen/**`.
  Only `@bosco/api-client` defines it.
- `build`: depends on upstream `^build` and `generate`; outputs `dist/**`.
- `typecheck`, `test`: depend on `^build` and `generate`.
- `test:e2e` (never cached): depends on the workspace `build` and on
  `@bosco/api#build`, and passes `CI`, `E2E_PORT`, `WEB_DIST` through.
- `test:integration` (never cached): depends on `^build` and passes
  `DATABASE_URL` through; `@bosco/db` and `@bosco/api` define it.

See [Development workflow](../workflows/development.md) for the gate built
on top of these tasks.
