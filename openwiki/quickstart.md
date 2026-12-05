---
type: guide
title: Quickstart
description: What Bosco is on main today, how to install it and run the checks, and where in this wiki to look for each kind of task.
tags: [quickstart, onboarding, overview]
sources:
  - id: openwiki-source-80276df55c8da3940ca5955f
    resource: repo://apps/api/package.json
  - id: openwiki-source-1ac92a537541dc012895d5ce
    resource: repo://apps/api/src/app.module.ts
  - id: openwiki-source-7c7a4c4b81e392d6121624b8
    resource: repo://apps/api/src/config/env.ts
  - id: openwiki-source-ac07cae48b06bdae0960d54e
    resource: repo://apps/api/src/main.ts
  - id: openwiki-source-b5585a6d1c1418e2030da2e0
    resource: repo://apps/api/src/modules/registry.ts
  - id: openwiki-source-99de51df25f29bfc72caf823
    resource: repo://apps/web/package.json
  - id: openwiki-source-f317ee207e1653d2033c81a4
    resource: repo://CONTRIBUTING.md
  - id: openwiki-source-bb1ebe868e35e9e500714501
    resource: repo://Dockerfile
  - id: openwiki-source-0b2fbb001bfce963be344f52
    resource: repo://docs/install.en.md
generated: { by: "claude-code", at: "2026-12-05T12:51:12.137Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---

# Quickstart

Bosco is a self-hosted, open-source (Apache-2.0) tool that gathers an
engineering manager's daily work: people, tasks, projects, team metrics.
The code on `main` is the socle v0 in progress (lots 1 to 7): an API
with sign-in (local mode by default, Google Workspace opt-in), rights
derived from manager attachments, people and team routes, per-manager
encryption keys under an installation master key, and the module framework;
a CI-checked OpenAPI contract and the typed client generated from it; and a
bilingual (French / English) React + Vite interface served by the API. Two
modules are compiled in, the `career` product module and the `example-notes`
example, and `BOSCO_MODULES` enables them.

Since lot R7 the Docker image (`docker compose up -d --build --wait`, see
`docs/install.en.md`) runs the Rust API, the axum server `bosco-api` under
`crates/`, in a distroless image; see [Rust API crate](architecture/rust-api.md).
The NestJS API (`apps/api`) is still in the repository as the legacy stack an
install can roll back to, with limits listed in `docs/install.en.md`, and its
dev command below still works for front-end work. The README's status section
still describes lot 2.

## Get running

```bash
corepack pnpm install
pnpm lint && pnpm format:check && pnpm typecheck && pnpm test
```

The API needs Postgres: it applies migrations at startup and refuses to
start without `DATABASE_URL`. Start the local database first (below), then,
in two separate terminals (each command stays in the foreground):

```bash
pnpm --filter @bosco/api dev     # API on http://localhost:3000/api
pnpm --filter @bosco/web dev     # Vite dev server, proxies /api
```

Local database (Docker), needed by the API and by `pnpm test:integration`:

```bash
docker compose up -d postgres && cp .env.example .env
pnpm db:migrate && pnpm db:seed  # schema, then fictitious demo data
```

See [Core data model](architecture/data-model.md).

Full gate, CI jobs and the browser smoke test:
[Development workflow](workflows/development.md).

## Where to look

| I want to… | Read |
| --- | --- |
| Understand the repository layout and how the workspaces fit | [Monorepo architecture](architecture/overview.md) |
| Change server behaviour, env variables, security headers, SPA serving | [API application](architecture/api.md) |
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
