---
type: workflow
title: Development workflow, CI and releases
description: The local quality gate, the three GitHub Actions CI jobs (quality checks, PostgreSQL integration tests and the Playwright end-to-end smoke test), coverage floors, and how release-please turns Conventional Commits into versions.
tags: [workflow, ci, testing, e2e, release]
sources:
  - id: openwiki-source-3b8afd6a09547a6a87c1516c
    resource: repo://.claude/factory/project.md
  - id: openwiki-source-164e2da859b5277df81c7d94
    resource: repo://.github/workflows/ci.yml
  - id: openwiki-source-a2f4abc06f837a45024baadd
    resource: repo://.github/workflows/claude-review.yml
  - id: openwiki-source-74470ca052367d6df236d301
    resource: repo://.github/workflows/human-review.yml
  - id: openwiki-source-46fa34397e41ebf7491c7359
    resource: repo://.github/workflows/release-please.yml
  - id: openwiki-source-1ff8d6f905ce8f5f1277f4d6
    resource: repo://apps/api/vitest.integration.config.ts
  - id: openwiki-source-f469b7a642bc037994fc2b53
    resource: repo://apps/web/e2e/fixtures.ts
  - id: openwiki-source-026e6bf45864745641babf67
    resource: repo://apps/web/e2e/home.spec.ts
  - id: openwiki-source-897d42a279d6b2bbf5c1a60b
    resource: repo://apps/web/e2e/teams.spec.ts
  - id: openwiki-source-b718d27c389d0cfab47c5b2a
    resource: repo://apps/web/playwright.config.ts
  - id: openwiki-source-6fe10cfb5ec054ca681eb262
    resource: repo://apps/web/vitest.config.ts
  - id: openwiki-source-a090cecb71c7003c8ada0a5a
    resource: repo://packages/db/vitest.integration.config.ts
  - id: openwiki-source-482fa4ca84f42b04ba025fc1
    resource: repo://release-please-config.json
  - id: openwiki-source-440ae1e215cb02721dda855c
    resource: repo://turbo.json
generated: { by: "claude-code", at: "2026-11-30T19:39:39.673Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-11-30T19:39:39.673Z
---

# Development workflow, CI and releases

## Setup

Node.js 24+, pnpm through corepack. In a fresh clone or worktree:

```bash
corepack pnpm install
```

The API reads optional settings from `apps/api/.env` (see
`apps/api/.env.example` and [API application](../architecture/api.md)).
To try encryption, set `BOSCO_MASTER_KEY_FILE` to a file outside the repo,
for example `openssl rand -base64 32 > ~/.config/bosco/master-key`; unset,
the API starts without encryption.
`pnpm --filter @bosco/api dev` and `pnpm --filter @bosco/web dev` run the
two apps with the Vite proxy in between.

## The quality gate

Run from the repository root; CI runs the same commands
(`.claude/factory/project.md`, Quality gate, is the reference list):

| Command | Checks |
| --- | --- |
| `pnpm install --frozen-lockfile` | lockfile parses and is current |
| `pnpm lint` | ESLint in every workspace (turbo) |
| `pnpm format:check` | Prettier on the whole tree (`.prettierignore` skips generated files and `openwiki/`) |
| `pnpm typecheck` | `tsc --noEmit` per workspace, after client generation |
| `pnpm test` | Vitest in every workspace, with coverage |
| `pnpm openapi:check` | committed `apps/api/openapi.json` matches the routes ([contract flow](../architecture/openapi-contract.md)) |
| `pnpm i18n:check` | `fr.json` and `en.json` have the same keys ([web app](../architecture/web.md)) |
| `pnpm test:e2e` | Playwright smoke test in Chromium |
| `pnpm test:integration` | DB, rights, crypto or module changes: migrations, seed and constraints against a real Postgres (`DATABASE_URL`) |

Coverage: every workspace enforces 80 % lines, functions, branches and
statements. `apps/web` does it in its `vitest.config.ts`; `@bosco/db` and
`apps/api` do it in their integration run (`vitest.integration.config.ts`),
which includes their unit tests, since database and sign-in code is never
tested on a mock. Floors are not edited inside an unrelated change.

## End-to-end smoke test

`pnpm test:e2e` makes turbo build the web app and the API, then Playwright
(`apps/web/playwright.config.ts`) starts two `node ../api/dist/main.js`
servers on one database (`DATABASE_URL`, read from the root `.env`
locally; the API migrates it at startup): local mode (the default) on `127.0.0.1:4310`
(override with `E2E_PORT`) and Google mode, with placeholder credentials,
on `localhost` at the next port. It waits for `/api/health` on both and
drives Chromium against the app exactly as it ships: one process, real
security headers. Every spec runs against the local-mode server except
`e2e/google.spec.ts`. They check that:

- the home page loads in French and shows the API version from health;
- switching to English updates the page and survives a reload;
- local mode shows the local manager, with no sign-in link;
- a deep link (`/people/42`) is served by the SPA at its own URL;
- in local mode the manager adds a person and sees them listed, and
  creates a team, adds a person to it, then removes them
  (`e2e/teams.spec.ts`);
- Google mode, signed out, links to `/api/auth/login`, and a refused
  sign-in shows a short message and cleans the address bar.

An auto fixture fails any test whose page logs a console error or throws,
which catches a CSP that blocks the app. Install Chromium once per machine
with `pnpm --filter @bosco/web exec playwright install chromium`.

## CI (`.github/workflows/ci.yml`)

Runs on every pull request and on pushes to `main`, with read-only
permissions and in-progress runs cancelled per ref. Every job uses Node 24
and the pnpm version from `packageManager`.

- **`quality`** (Lint, format, typecheck, tests): frozen install, then
  `lint`, `format:check`, `typecheck`, `test`, `openapi:check`,
  `i18n:check`.
- **`integration`** (PostgreSQL): a `postgres:19` service container, frozen
  install, then `pnpm test:integration` with `DATABASE_URL` set
  ([core data model](../architecture/data-model.md)).
- **`e2e`** (End-to-end smoke): a `postgres:19` service container, frozen
  install, Chromium with system deps,
  `pnpm test:e2e`; on failure it uploads the Playwright report and traces
  for seven days.

## Pull request reviews

- **`claude-review.yml`** (Claude review): runs the Claude Code action on a
  PR opened, reopened or marked ready (not drafts, forks or Dependabot),
  and again when someone comments `@claude review`. It posts as
  `github-actions[bot]` and may add the `needs-human-review` label.
- **`human-review.yml`** (Human review gate): runs from `main`
  (`pull_request_target`, `workflow_run`), so a PR cannot edit its own
  gate. Its status fails while a PR needs a human and lacks the
  `human-approved` label. See [Conventions](../conventions/factory.md#automated-review).

## Releases

`.github/workflows/release-please.yml` runs release-please on each push to
`main`. It reads the Conventional Commits merged since the last release and
keeps a release PR open that bumps the version and updates `CHANGELOG.md`;
merging that PR tags the release.

- `fix` → patch, `feat` → minor, `!` / `BREAKING CHANGE:` → major, except
  that breaking changes bump the minor while below 1.0.0
  (`bump-minor-pre-major`).
- One version for the whole repo (`.release-please-manifest.json`), also
  written into `apps/api`, `apps/web` and `packages/api-client`
  `package.json` files. The API reports that version on `/api/health`.

Commit rules are summarised in
[Conventions](../conventions/factory.md#commits-and-prs).
