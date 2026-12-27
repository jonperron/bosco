---
type: workflow
title: Development workflow, CI and releases
description: The local quality gate, the GitHub Actions CI jobs (quality checks, Rust checks, fuzzing, the sqlx cache, PostgreSQL integration tests, the Playwright end-to-end smoke test and the Docker compose smoke test), coverage floors, and how release-please turns Conventional Commits into versions.
tags: [workflow, ci, testing, e2e, release]
sources:
  - resource: repo://apps/api/scripts/blackbox.mjs
  - id: openwiki-source-3b8afd6a09547a6a87c1516c
    resource: repo://.claude/factory/project.md
  - id: openwiki-source-f321617845759e679ff8cea7
    resource: repo://.claude/rules/testing.md
  - id: openwiki-source-164e2da859b5277df81c7d94
    resource: repo://.github/workflows/ci.yml
  - id: openwiki-source-46fa34397e41ebf7491c7359
    resource: repo://.github/workflows/release-please.yml
  - id: openwiki-source-f469b7a642bc037994fc2b53
    resource: repo://apps/web/e2e/fixtures.ts
  - id: openwiki-source-026e6bf45864745641babf67
    resource: repo://apps/web/e2e/home.spec.ts
  - id: openwiki-source-cfde7833608ad74d30f4caf0
    resource: repo://apps/web/e2e/tasks.spec.ts
  - id: openwiki-source-897d42a279d6b2bbf5c1a60b
    resource: repo://apps/web/e2e/teams.spec.ts
  - id: openwiki-source-b718d27c389d0cfab47c5b2a
    resource: repo://apps/web/playwright.config.ts
  - id: openwiki-source-6fe10cfb5ec054ca681eb262
    resource: repo://apps/web/vitest.config.ts
  - id: openwiki-source-482fa4ca84f42b04ba025fc1
    resource: repo://release-please-config.json
  - id: openwiki-source-440ae1e215cb02721dda855c
    resource: repo://turbo.json
generated: { by: "claude-code", at: "2026-12-08T06:32:38.689Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-08T06:32:38.689Z
---

# Development workflow, CI and releases

## Setup

Node.js 24+, pnpm through corepack. In a fresh clone or worktree:

```bash
corepack pnpm install
```

The server (`cargo run -p bosco-api`) reads its settings from the root
`.env` (see `.env.example` and [Rust API crate](../architecture/rust-api.md)).
To try encryption, set `BOSCO_MASTER_KEY_FILE` to a file outside the repo,
for example `openssl rand -base64 32 > ~/.config/bosco/master-key`; unset,
the server starts without encryption.
`cargo run -p bosco-api` and `pnpm --filter @bosco/web dev` run the two
with the Vite proxy in between.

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
| `pnpm openapi:check` | committed `apps/api/openapi.json` matches the Rust document ([contract flow](../architecture/openapi-contract.md)) |
| `pnpm i18n:check` | `fr.json` and `en.json` have the same keys ([web app](../architecture/web.md)) |
| `pnpm test:e2e` | Playwright smoke test in Chromium |
| `pnpm test:integration` | DB, rights, crypto or module changes: the black-box suite against the Rust binary on a throwaway database (`DATABASE_URL`, [black-box tests](black-box-api-tests.md)) |
| `cargo test --workspace` | the Rust unit and integration tests (the latter need the compose Postgres) |

Coverage: every workspace enforces 80 % lines, functions, branches and
statements. `apps/web` does it in its `vitest.config.ts`; the Rust crates
have the same floor as a target measured by hand with `cargo llvm-cov`; CI runs
no Rust coverage step, so it does not enforce it. The black-box suite has no
coverage (the code under test runs in another process). Floors are not
edited inside an unrelated change.

## End-to-end smoke test

`pnpm test:e2e` makes turbo build the web app and the Rust binary
(`@bosco/api-rs#build`), then Playwright (`apps/web/playwright.config.ts`)
starts three `target/debug/bosco-api` servers on one database
(`DATABASE_URL`, read from the root `.env` locally; the server migrates it
at startup): local mode (the default) on `127.0.0.1:4310`
(override with `E2E_PORT`), with `BOSCO_MODULES=career,tasks,surveys,budget,dora,feeds` (and `SMTP_URL` to a loopback sink on `E2E_SMTP_PORT`, default 2525); a second local-mode server two ports up for the `local-erase` project; and Google mode, with placeholder credentials,
on `localhost` at the next port. It waits for `/api/health` on each and
drives Chromium against the app exactly as it ships: one process, real
security headers. Every spec runs against the local-mode server except
`e2e/google.spec.ts` and `e2e/people-export.spec.ts`: the erase spec runs
in the `local-erase` project after the other local specs (an erase while
another worker loads 1:1s would 404 there), on its own server so their
writes do not spend its per-manager write limit. The page-problem fixture
(`e2e/fixtures.ts`) fails a spec on any console or page error, except the
expected 404 `placement_not_found` and the 422 the SSRF guard answers to
the loopback feed `feeds.spec.ts` follows. They check that:

- the home page loads in French and shows the API version from health;
- switching to English updates the page and survives a reload;
- local mode shows the local manager, with no sign-in link;
- a deep link (`/people/42`) is served by the SPA at its own URL;
- in local mode the manager adds a person and sees them listed, and
  creates a team, adds a person to it, then removes them
  (`e2e/teams.spec.ts`);
- Google mode, signed out, links to `/api/auth/login`, and a refused
  sign-in shows a short message and cleans the address bar.
- the career screens (`one-on-ones`, `objectives`, `training-plan`,
  `career-profile`, `plan-builder` specs) and the person export
  (`people-export.spec.ts`) work end to end;
- in local mode the manager adds a task, ticks it, drags it to a time and
  undates it (`e2e/tasks.spec.ts`).

The local server also enables `surveys`, with `SMTP_URL` pointing at a loopback
SMTP sink the spec runs (`E2E_SMTP_PORT`, default 2525).

An auto fixture fails any test whose page logs a console error or throws,
which catches a CSP that blocks the app. Install Chromium once per machine
with `pnpm --filter @bosco/web exec playwright install chromium`.

## CI (`.github/workflows/ci.yml`)

Runs on every pull request and on pushes to `main`, with read-only
permissions and in-progress runs cancelled per ref. The `quality`, `rust`,
`integration` and `e2e` jobs set up Node 24 and the pnpm version from
`packageManager`; `fuzz` and `sqlx-cache` use only the Rust toolchains, and
`docker` only Docker.

- **`quality`** (Lint, format, typecheck, tests): frozen install, then
  `lint`, `format:check`, `typecheck`, `test`, `openapi:check`,
  `i18n:check`.
- **`rust`** (Rust fmt, clippy, deny, tests): a `postgres:19` service
  container, then `cargo fmt --all --check`, `cargo clippy --locked
  --workspace --all-targets -- -D warnings`, `cargo test --locked
  --workspace` (with the integration tests) and cargo-deny (licences,
  advisories, bans, sources).
- **`fuzz`**: the `bosco-crypto` parser fuzz targets on a dated nightly,
  60 s per target.
- **`sqlx-cache`**: migrates a `postgres:19` service from
  `crates/bosco-db/migrations` (`sqlx migrate run`) and fails when `cargo sqlx prepare --check`
  finds the committed `.sqlx/` cache out of date.
- **`integration`** (PostgreSQL): a `postgres:19` service container, frozen
  install, then `pnpm test:integration` with `DATABASE_URL` set (the
  black-box suite, see [Black-box API tests](black-box-api-tests.md)).
- **`e2e`** (End-to-end smoke): a `postgres:19` service container, frozen
  install, Chromium with system deps,
  `pnpm test:e2e` against the Rust binary; on failure it uploads the Playwright report and traces
  for seven days.
- **`docker`**: builds the image with a throwaway `.env` and master key,
  checks that Google mode and local mode (loopback only) start healthy
  under docker compose, then tears down.

## Claude PR review (`.github/workflows/claude-code-review.yml`)

Runs `anthropics/claude-code-action` on every non-draft pull request opened
by a person (bot and release-please PRs are skipped). Claude reads the diff
and posts inline comments plus a summary. Needs the repository secret
`CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`).

## Releases

`.github/workflows/release-please.yml` runs release-please on each push to
`main`. It reads the Conventional Commits merged since the last release and
keeps a release PR open that bumps the version and updates `CHANGELOG.md`;
merging that PR tags the release.

- `fix` → patch, `feat` → minor, `!` / `BREAKING CHANGE:` → major, except
  that breaking changes bump the minor while below 1.0.0
  (`bump-minor-pre-major`).
- One version for the whole repo (`.release-please-manifest.json`), also
  written into the `apps/api`, `apps/web`, `packages/api-client`,
  `crates/bosco-api`, `crates/bosco-crypto` and `crates/bosco-db`
  `package.json` files, the workspace `Cargo.toml` and the matching
  `Cargo.lock` entries. The API reports that version on `/api/health`.

Commit rules are summarised in
[Conventions](../conventions/factory.md#commits-and-prs).
