---
type: guide
title: Quickstart
description: What Bosco is on main today, how to install it and run the checks, and where in this wiki to look for each kind of task.
tags: [quickstart, onboarding, overview]
sources:
  - id: openwiki-source-99de51df25f29bfc72caf823
    resource: repo://apps/web/package.json
  - id: openwiki-source-f317ee207e1653d2033c81a4
    resource: repo://CONTRIBUTING.md
  - id: openwiki-source-35d4c06c630a7fdf3ca5b190
    resource: repo://crates/bosco-api/src/config.rs
  - id: openwiki-source-f608e1f2f930232a6d54a807
    resource: repo://crates/bosco-api/src/main.rs
  - id: openwiki-source-5cae2828e1450cea4316aeb1
    resource: repo://crates/bosco-api/src/modules.rs
  - id: openwiki-source-733b601dbaeaa0b853fa677d
    resource: repo://crates/bosco-db/tests/demo_seed.rs
  - id: openwiki-source-bb1ebe868e35e9e500714501
    resource: repo://Dockerfile
  - id: openwiki-source-0b2fbb001bfce963be344f52
    resource: repo://docs/install.en.md
  - id: openwiki-source-851a24a3325287ce3fe44e86
    resource: repo://packages/db/src/seed.ts
generated: { by: "claude-code", at: "2026-12-08T20:19:15.075Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-08T20:19:15.075Z
---

# Quickstart

Bosco is a self-hosted, open-source (Apache-2.0) tool that gathers an
engineering manager's daily work: people, tasks, projects, team metrics.
The code on `main` is the socle v0 in progress (lots 1 to 7): a Rust API
server with sign-in (local mode by default, Google Workspace opt-in), rights
derived from manager attachments, people and team routes, per-manager
encryption keys under an installation master key, and the module framework;
a CI-checked OpenAPI contract and the typed client generated from it; and a
bilingual (French / English) React + Vite interface served by the API. Seven
modules are compiled in, the `career`, `tasks`, `surveys`, `budget`, `dora` and `feeds` product
modules (see [Career](modules/career.md), [Tasks](modules/tasks.md),
[Surveys](modules/surveys.md), [Budget](modules/budget.md), [DORA](modules/dora.md),
[Feeds](modules/feeds.md)) and the
`example-notes` example, and `BOSCO_MODULES` enables them.

The server is the axum binary `bosco-api` under `crates/`; the Docker image
(`docker compose up -d --build --wait`, see `docs/install.en.md`) runs it
alone in a distroless image; see [Rust API crate](architecture/rust-api.md).
The NestJS API is gone: `apps/api` only keeps the committed OpenAPI contract
and the black-box test suite, and rolling back to the Node image is no
longer possible.

## Get running

```bash
corepack pnpm install
pnpm lint && pnpm format:check && pnpm typecheck && pnpm test
```

The server needs Postgres and the Rust toolchain: it applies the migrations
of `crates/bosco-db/migrations` at startup and refuses to start without
`DATABASE_URL`. Start the local database first:

```bash
docker compose up -d postgres && cp .env.example .env
```

Then, in two separate terminals (each command stays in the foreground):

```bash
cargo run -p bosco-api           # API on http://localhost:3000/api, migrates the database
pnpm --filter @bosco/web dev     # Vite dev server, proxies /api
```

For demo data, run `pnpm db:seed` once the server has migrated the database
(the seed does not migrate). In local mode, start the server first: the
person the start linked to the `local` account becomes the demo manager
(it owns both demo teams and manages the 12 demo people). In Google mode,
seed before anyone signs in. The seed refuses a database holding other
people or teams, an organisation not named `Demo organisation`, any account
but `local`, or a `local` account linked to no person; it locks the core
tables while it checks, so a running server's writes to them wait for it
(reads go on; a rare lock-order deadlock fails one side, retry it). `pnpm test:integration` runs the black-box
suite and `cargo test --workspace` the Rust tests (both need the compose Postgres).

See [Core data model](architecture/data-model.md).

Full gate, CI jobs and the browser smoke test:
[Development workflow](workflows/development.md).

## Where to look

| I want to… | Read |
| --- | --- |
| Understand the repository layout and how the workspaces fit | [Monorepo architecture](architecture/overview.md) |
| Change server behaviour, env variables, security headers, SPA serving | [Rust API crate](architecture/rust-api.md) |
| Change the core tables, migrations or the demo seed | [Core data model](architecture/data-model.md) |
| Encrypt private data, or handle the master key and its rotation | [Encryption](architecture/encryption.md) |
| Write or enable a module | [Module framework](architecture/modules.md) |
| Add or change an endpoint and keep the client in sync | [OpenAPI contract flow](architecture/openapi-contract.md) |
| Change the UI or add a translated string | [Web application and i18n](architecture/web.md) |
| Know which checks must pass and what CI runs | [Development workflow](workflows/development.md) |
| Cut a release or pick a commit type | [Development workflow](workflows/development.md#releases) |
| Follow the agent and contributor rules (worktrees, reviews, merging) | [Conventions](conventions/factory.md) |

## Source of truth

Source code and tests are authoritative; this wiki summarises and links.
Contributor rules live in `CLAUDE.md`, `.claude/` and `CONTRIBUTING.md`; the
data collection charter is in `docs/data-collection-charter.en.md` (French:
`docs/data-collection-charter.fr.md`).
