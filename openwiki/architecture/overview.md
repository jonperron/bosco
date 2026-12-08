---
type: architecture
title: Monorepo architecture
description: Layout of the Bosco pnpm + Turborepo monorepo, its four current workspaces, how they depend on each other at build and run time, and the Turborepo task graph.
tags: [architecture, monorepo, pnpm, turborepo, typescript]
sources:
  - id: openwiki-source-80276df55c8da3940ca5955f
    resource: repo://apps/api/package.json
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
  - id: openwiki-source-5cae2828e1450cea4316aeb1
    resource: repo://crates/bosco-api/src/modules.rs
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
generated: { by: "claude-code", at: "2026-12-08T06:32:38.689Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-08T06:32:38.689Z
---

# Monorepo architecture

Bosco is a self-hosted, Apache-2.0 tool for engineering managers. The code
on `main` is the start of the socle v0, which delivers identity, access
control, the module framework, GDPR export/deletion and packaging (no
management feature). Those socle capabilities land lot by lot; today the
repository holds the Rust server, a web
app and the typed client that joins them. Project principles (team-level
metrics only, encrypted private notes, modules talking only through the
core contract API) are listed in `CLAUDE.md`.

## Workspaces

`pnpm-workspace.yaml` declares `apps/*`, `packages/*` and `crates/*` (the
Rust crates carry a `package.json` so Turborepo runs their cargo tasks). The
modules under `modules/*` are Cargo workspace members only.

| Workspace | Package | What it is | Page |
| --- | --- | --- | --- |
| `apps/api` | `@bosco/api` | Test-only workspace: the committed `openapi.json` and the black-box HTTP suite run against the Rust binary (the Nest backend is gone) | [Black-box API tests](../workflows/black-box-api-tests.md) |
| `apps/web` | `@bosco/web` | React + Vite frontend, French and English | [Web application](web.md) |
| `packages/api-client` | `@bosco/api-client` | Typed `openapi-fetch` client generated from the contract | [OpenAPI contract flow](openapi-contract.md) |
| `packages/db` | `@bosco/db` | TypeScript mirror of the `core` schema and query helpers for the tests, and the demo seed (`pnpm db:seed`); no migrations | [Core data model](data-model.md) |
| `packages/crypto` | `@bosco/crypto` | TypeScript envelope encryption (format v3), used by the tests to read and write what the server stores | [Encryption](encryption.md) |
| `modules/fixture` | crate `bosco-module-fixture` | Test-only module proving the framework; dev-dependency of `bosco-api` only, never registered | [Module framework](modules.md) |
| `modules/career` | crate `bosco-module-career` | The career product module (1:1s, objectives, paths, training plan, plan builder) | [Career module](../modules/career.md) |
| `modules/example-notes` | crate `bosco-module-example-notes` | Example module (encrypted notes) | [Module framework](modules.md) |
| `modules/tasks` | crate `bosco-module-tasks` | The manager's own tasks and week calendar | [Tasks module](../modules/tasks.md) |
| `modules/surveys` | crate `bosco-module-surveys` | Anonymous surveys answered through a tokenized mail link | [Surveys module](../modules/surveys.md) |
| `modules/budget` | crate `bosco-module-budget` | Team budget per year: allocations, open positions, licences, expenses | [Budget module](../modules/budget.md) |
| `modules/dora` | crate `bosco-module-dora` | DORA delivery metrics per team, pushed by CI with per-team tokens (`ingest` right) | [DORA module](../modules/dora.md) |
| `modules/feeds` | crate `bosco-module-feeds` | The manager's personal RSS, Atom and JSON feeds, refreshed hourly (`fetch` right) | [Feeds module](../modules/feeds.md) |
| `crates/bosco-api` | `@bosco/api-rs` | The shipped axum server (the Docker image's entrypoint since R7): API, web app, job runner, `healthcheck` and `rotate-master-key` subcommands | [Rust API crate](rust-api.md) |
| `crates/bosco-contract` | `@bosco/contract-rs` | Rust rights, people, teams, GDPR and module contract services | [Rights core in Rust](rust-contract-rights.md) |
| `crates/bosco-core` | `@bosco/core-rs` | Core-only Rust operations (master key, local rights, sign-in, erasure, module setup) | [bosco-core](rust-core.md) |
| `crates/bosco-crypto` | `@bosco/crypto-rs` | Rust port of the envelope encryption (format v3) | [Crypto test vectors](crypto-test-vectors.md) |
| `crates/bosco-db` | `@bosco/db-rs` | sqlx access to the `core` schema, the core migrations (`migrations/`) and their runner | [Core data model](data-model.md) |

The target layout in `CLAUDE.md` (database schema, modules, guides) is
created lot by lot; only what exists on `main` is described here.

## How the pieces connect

```text
crates/bosco-api ──writes──▶ apps/api/openapi.json ──generate──▶ packages/api-client
   │                                                         │ workspace:*
   │                                                         ▼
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
  `/api` to the Rust server on port 3000.

## Tooling

- Node.js 24 or newer (`engines`), pnpm pinned through `packageManager`.
- Root scripts delegate to Turborepo: `build`, `lint`, `typecheck`, `test`,
  `test:e2e`, `test:integration`; `db:seed` targets `@bosco/db` (the server
  migrates at startup, there is no `db:migrate`); `crypto:rotate-master-key`
  runs `bosco-api rotate-master-key` through cargo; `format:check` runs Prettier on the whole tree;
  `openapi:check` runs the `bosco-api` `openapi` binary and diffs the file;
  `i18n:check` targets the web app.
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
  `@bosco/api-rs#build` (the Rust binary), and passes `CI`, `E2E_PORT`,
  `WEB_DIST`, `DATABASE_URL` and `SQLX_OFFLINE` through.
- `test:integration` (never cached): depends on `^build` and passes
  `DATABASE_URL` and `SQLX_OFFLINE` through; `@bosco/api` defines it (the
  black-box suite).
- `lint`, `build` and `test` pass `SQLX_OFFLINE` through, so cargo checks
  sqlx queries against the committed `.sqlx/` cache in CI.

See [Development workflow](../workflows/development.md) for the gate built
on top of these tasks.
