# Factory project profile — bosco

The factory subagents (`issue-driver`, `pr-consolidator`, `pr-rebaser`,
`bot-review-responder`, `behaviour-differ`) are repo-agnostic: everything
specific to this repository lives here. To reuse them elsewhere, copy
`.claude/agents/{issue-driver,pr-consolidator,pr-rebaser,bot-review-responder,behaviour-differ}.md`
and write a new copy of this file with the same headings.

Status (2026-11-29): lots 1 to 4 of the socle v0 are delivered and the
`@bosco/crypto` package of lot 6 exists (see the "Avancement" table of
`local/Plan socle v0.md`). The commands below are the scripts of the root
`package.json`; if one is missing, say so in the report rather than
inventing a replacement.

## Repository

- GitHub: `jonperron/bosco` (confirmed by the user, 2026-11-21).
- Planning docs — `local/Résumé Bosco.md`, `local/Plan socle v0.md` — are
  local-only: `local/` is git-ignored, so worktrees do not have it. Read them
  in the primary checkout (first line of `git worktree list`) and report if
  the file is missing. Never copy them into the repo or into a PR.
- Base branch: `main` (never commit on it, never merge into it locally)
- Conventions: `CLAUDE.md`, `.claude/rules/*.md`
- Commit messages: `.claude/rules/commit-messages.md`
- Commit trailer and PR body footer: the attribution lines the harness
  gives for the session (see `.claude/rules/commit-messages.md`).

## Stack

- **Runtime: Node.js ≥24** (current LTS; also covers vitest 5.x, which needs ≥22.12).
- Monorepo: pnpm + Turborepo; npm scripts only through pnpm
- Backend: Rust (`crates/bosco-api`, axum + sqlx), OpenAPI generated from the routes into
  `apps/api/openapi.json` (a test-only workspace), typed client
- Frontend: React + Vite (`apps/web`), i18n fr/en
- Data: PostgreSQL only, sqlx, SQL migrations in `crates/bosco-db/migrations` (replayable, run by
  the server at start)
- Modules: manifest + one Postgres schema per module, contract API to the core
- Users: managers only. The people they manage have no account and never
  sign in; the one exception is a module with the `public` right serving
  them a token-scoped public form (`/s#<token>` in the web app,
  `/api/public/modules/<name>/` in the API: no session, a write limit per
  client IP, no `CoreContract`). That is a form, never an account.
- Tests: Vitest for the frontend and the black-box API suite, `cargo test` for the crates
- Release: release-please, driven by Conventional Commits; deploy: one Docker image, docker compose
- CI: GitHub Actions — tests, OpenAPI contract check, i18n fr/en

## Git quirks

- A branch checked out in another worktree cannot be checked out again. To
  update a PR whose branch lives elsewhere, work on a new local branch from
  `origin/<branch>` and push with
  `--force-with-lease=<branch>:origin/<branch> origin <local>:<branch>`.
- `gh` is on the normal PATH; use it bare.
- A `git fetch` can fail on a ref lock while another agent fetches in
  parallel: run it again.

## Shell quirks

- The plan runs with the PR flow, so `gh` and network access to GitHub are
  expected to be permitted for factory sessions; if a `gh` call is denied,
  report and stop rather than working around it.
- Waiting: foreground `sleep` is blocked and subagents have no Monitor
  tool. Write a small poll script with the Write tool and start it with
  Bash `run_in_background`; it loops `sleep 30`, polls `gh`, prints and
  exits when done or when the budget is spent. Read its output when the
  harness says it finished (loop.md, After the push, step 1). A single
  one-shot `gh api` call does not wait.
- The `rtk` output filter rewrites shell commands: it truncates or hides
  `cat`, `grep` and test output, and can print "body elided" in place of
  code. Read files with the Read tool, search with the Grep tool, and use
  `rtk proxy <cmd>` when you need a command's raw output.
- Scratchpad: shared by every agent and cleared when the session
  restarts. Use a subfolder named after your branch, never fixed file
  names (`poll.sh`, `pr.md`): other agents overwrite them.
- When the auto-mode classifier is active, run Bash calls one at a time:
  parallel calls can lose its verdict. If calls still fail with "no
  verdict", stop and report where you are rather than retrying.
- To compare with `main`, export it with `git archive origin/main` into
  the scratchpad; do not touch the primary checkout.
- One repository checkout is the primary one (first line of `git worktree
  list`). Never build, test or push from it unless your caller explicitly
  assigned it to you.
- Parallel git calls that write state (fetch, commit, worktree) can collide:
  run them one at a time; independent read-only calls may run in parallel.

## Worktree setup

Run first in every fresh worktree, before you build or test:

```bash
pnpm install
cp .env.example .env            # then fill the values the task needs
docker compose up -d postgres
```

The Rust server migrates the database when it starts; there is no separate
migration command. Several worktrees share one machine. If another worktree's compose
Postgres already holds the port, reuse it (point `DATABASE_URL` and
`POSTGRES_PORT` at it) instead of starting a second one, and leave it
running when you finish: it is not yours.

The Postgres database is the only external dependency; tasks that touch
migrations, rights, encryption or modules need a real database, never a mock
of one. Keep generated files (`dist/`, generated OpenAPI client) uncommitted.

## Before every commit

- `pnpm lockfile` (`pnpm-lock.yaml`) merges can be wrong without a conflict:
  two dependency PRs can each add the same package and git keeps both copies,
  and `main` goes red. Merge PRs that touch `pnpm-lock.yaml`
  (Dependabot's included) one at a time, each on CI that includes current
  `main`.
- `git status` must show no generated client, `.env`, `dist/` or local
  databases staged.
- A new dependency states its licence in the commit message, and the licence
  is Apache-2.0-compatible: no GPL, AGPL or SSPL anywhere. Refuse and report
  otherwise.
- Test fixtures stay anonymous: no real names, emails, or data that looks
  like an export of a real system (Lucca, Jira, annuaires). Replace anything
  close to personal data with generated records, and note it in the report.

## Quality gate

All must pass, from the worktree root:

```bash
pnpm install --frozen-lockfile  # pnpm-lock.yaml parses and is current
pnpm lint
pnpm format:check
pnpm typecheck
pnpm test                       # unit tests, all workspaces, via turbo (vitest, cargo)
pnpm openapi:check              # contract: generated OpenAPI matches committed
pnpm i18n:check                 # fr and en keys in sync
pnpm test:e2e                   # Playwright smoke: builds, API serves the app, Chromium
```

Rust crates (`crates/`, Cargo workspace at the root): `pnpm lint` and
`pnpm test` already run `cargo fmt --check`, clippy and `cargo test` for
them through turbo. When a change touches `*.rs` or `Cargo.*`, also run:

```bash
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo deny check                # licences, RustSec, bans; CI always runs it
```

The toolchain is pinned by `rust-toolchain.toml` (rustup installs it).
`cargo test --workspace` runs `bosco-db`'s integration tests: they need
`DATABASE_URL` (compose Postgres) and docker (`pg_dump` in the `postgres:19`
image); turbo's
`pnpm test` runs only its unit tests. `sqlx::query!` is checked against
the committed `.sqlx/` cache (`SQLX_OFFLINE=true` in CI). After a query
change, regenerate it against a database migrated from
`crates/bosco-db/migrations`, with the sqlx-cli version of `Cargo.lock`
(`cargo install sqlx-cli --version <v> --locked --no-default-features
--features postgres`):

```bash
sqlx migrate run --source crates/bosco-db/migrations
cargo sqlx prepare --workspace -- --all-targets   # CI: --check fails on drift
```

`pnpm test:e2e` needs Chromium once per machine:
`pnpm --filter @bosco/web exec playwright install chromium`. If it cannot be
installed, say so in the report; the CI `e2e` job must then prove it.

If `pnpm install --frozen-lockfile` fails only because `pnpm-lock.yaml` on
`main` lags a release, say so in the report and go on; any other failure
blocks.

Tasks that touch DB, rights, crypto or modules also need the integration
suite against the compose database: `pnpm test:integration`.
Say so in the report if a toolchain (docker, pnpm version) is missing; do not
claim it passed.
Report the frontend and backend coverage numbers; the plan targets the same
coverage discipline as the source project: minimum 80 % per workspace.

## Reviewer routing

| Changed files | Reviewer subagent |
| --- | --- |
| `crates/**`, `modules/**`, `Cargo.*`, `apps/api/**` (the API contract and black-box suite), `packages/**` (server side) | `backend-reviewer` |
| `apps/web/**`, i18n, UI components | `frontend-reviewer` |
| migrations, `*.sql`, `crates/bosco-db/**` | `backend-reviewer` + `security` |
| crypto (lot 6), OIDC (lot 4), rights (lot 5), module contract API | `security` |
| authentication: sign-in routes, sessions, the session guard, auth modes, rights checks | `security` plus an independent checklist security review (see below) |
| unauthenticated surface: public module routes (`/api/public/**`, `Module::public_routes`), public tokens, `/s` pages | `security` plus an independent checklist security review (see below) |
| `.github/**`, hooks, CI, Docker base image, dependency changes (root manifests, lockfile) | `security` (their merge is still a Merging-exception case for the user) |
| docs, guides, `*.md` only | none (docs sync only) |

Every task that changes a routed file also runs, after the reviewers, the
`build`, `linter` and `test` subagents. If one of them edits code or tests,
run the routed reviewers on that edit before you push.

Severity scale used by the loop: CRITICAL and MAJOR block; MINOR and NIT do
not.

Double security review (user, 2026-11-28): a diff that touches
authentication gets two security reviews that do not see each other: one
spawned with `.claude/agents/security.md`, one as a generic reviewer
working from an OWASP ASVS / OAuth security BCP checklist. Neither is told
about the other or about earlier reviews. Run both on a fixed commit (a
detached worktree at that SHA, removed afterwards), not on a worktree that
someone is still editing. Each CRITICAL or MAJOR from either one is
handled as in the quality loop; a point both raise is a strong signal.
Findings marked "needs a human decision" go in the report as questions
with a recommendation; a narrow fix that only tightens access is not a
decision, make it.

## Docs sync

There is no openspec tree here; the serialisation points are the docs and the
changelog instead. Behaviour or API changes must update, through the
`docs-sync` subagent, never by hand:

- the relevant module doc or guide under `docs/`, fr and en;
- a Conventional Commit type that matches the change (`fix` → patch,
  `feat` → minor, `!` or `BREAKING CHANGE:` → major, or minor while the
  version is below 1.0.0): release-please builds the version and
  CHANGELOG from it;
- `local/Plan socle v0.md` checkboxes only when a lot's done-criteria are
  met, and say so in the report — the plan files stay in French, and stay in
  `local/` (read them in the primary checkout).

Plan decisions (see "Décisions prises" in `local/Plan socle v0.md`): apply
them; they are settled. A question the plan does not answer, and that touches
the data model, security or who uses the tool, is open: implement the option
its code needs with the least commitment, list the question in the report,
and never decide it inside a PR. The user may redefine the project; when the
plan and a repo file disagree, the plan wins and the repo file is updated by
a PR.

Shared floors: do not edit coverage thresholds or the done-criteria list; a
PR that raises a floor does it alone, on final numbers measured after rebase.

## Automated PR reviewer

- None at the moment. The `Claude review` workflow (2026-11-29 to
  2026-12-02) was removed: it ran the same checklists as the reviewer
  subagents, posted 6 inline findings over 35 PRs, and flagged most PRs
  for a human, which stalled merges. Until a new bot is set up, the
  `bot-review-responder` step finds no bot: skip the wait and report
  "no automated reviewer". The notes below apply to the next one.

- Review comments: `gh api --paginate repos/<owner>/bosco/pulls/<N>/comments`
  (and `.../reviews`). Always pass `--paginate`; the default page holds 30.
- Reply: `gh api repos/<owner>/bosco/pulls/<N>/comments/<id>/replies -f body=...`
- Inline comments arrive in batches after the review summary. Count them
  with the API, never from the summary text: on lot 4 a responder reported
  "no inline comments" while five were waiting on the head.
- After a rebase onto a base that gained other PRs, the bot may comment on
  files that came from an already merged PR (10 of 11 comments on #38 were
  on #36's API files). Check whether the merged PR already answered the
  point: if so, reply "From #N (merged), answered there; not changed
  here", in that comment's own thread; if not, verify it like any other
  comment, and list a real
  defect in your report as follow-up work instead of widening this PR.
- Recurring themes on this repo (lot 4): unbounded waits (pool, locks,
  identity provider), partial failure between two writes, CSRF on write
  routes, raw driver errors in logs, rollout with an older instance still
  running. The reviewers' checklists cover them: catching them before the
  push saves a bot round.

## Merging

- Standing caller instruction (2026-11-21), overriding `loop.md`, After the
  push, step 6 ("merge only when your caller asks"): once every step-6
  criterion holds — every check on the head finished, each conclusion
  SUCCESS, SKIPPED or NEUTRAL, no unanswered review thread, the branch
  contains `origin/<base>`, `mergeStateStatus` not DIRTY or BLOCKED —
  merge without asking again, and say so in the report.
- Who merges (user reminder, 2026-12-07): every orchestrator merges the
  PRs it opened or drove — the main session its own, and an agent working
  in `pr` mode (`issue-driver`, `pr-consolidator`, `pr-rebaser`,
  `bot-review-responder`) the PR it was given. Do not hand a ready PR back
  to the caller or the user; only an auto-merge exception below goes to
  the user. Never merge a PR another orchestrator owns. Stacked PRs merge
  in order, the child retargeted to `main` before its parent merges.
- The merge command always runs on its own, never chained after a wait
  script; fetch again right before it.
- Auto-merge exceptions (2026-11-21). Do NOT merge, and report to the user,
  waiting for their explicit answer, when any of these holds:
  - a security finding stays open — anything real from the `security`
    subagent, or a bot/other review comment that is a security case. One
    you disproved with evidence (file:line, passing test) is not a real
    one: cite the evidence in the reply and carry on;
  - an architecture or design finding stays open — a change that moves a
    module boundary, the core contract API, the rights model, or the
    encryption design;
  - any reviewer (subagent or bot) states a human review is needed
    (same trigger as `loop.md`, After the push, step 3);
  - the PR settles a question the plan leaves open (see Docs sync, Plan
    decisions): do not even implement the choice — pick nothing, report the
    options;
  - a migration destroys or rewrites data: `DROP`, `ALTER` with possible
    loss, restructuring of the `core` schema or the manager-attachment
    history. A green gate does not prove an existing install's data
    survives; report the before/after shape and wait;
  - the PR touches the guardians: `.github/` workflows, hooks,
    `.claude/factory/` or `.claude/rules/`, the root manifests (runtime
    dependency changes), or the Docker base image. No verdict can
    make such a PR mergeable — the agent whose channel it edits would
    review itself. Always report and wait;
  - the change breaks existing installations: a new, removed or renamed
    `.env` variable, a migration required at upgrade, a breaking (`!`)
    commit. Report the upgrade path for every install and wait.
  In those cases the merge decision belongs to the user: report the
  finding, the candidates and the evidence, and merge only when they say
  so.
- **Guardians PRs shall NEVER be auto-merged**, even if all CI checks are green and reviewers pass. Always report and wait for an explicit user decision before merging any PR that touches guardians.
- If `gh pr merge` fails with a network or 5xx error (a 504 happened on
  #38), the merge may have gone through anyway: read `gh pr view <N>
  --json state` first, re-check the head SHA and the criteria, and only
  then retry once.
- Merge method: always `gh pr merge --rebase`, never `--merge` or
  `--squash`. The `main` ruleset requires a linear history, which rejects
  merge commits; rebasing also keeps every commit of the PR (user
  decision, 2026-11-25).

## Release PR (release-please)

- release-please opens and updates its PR with the workflow's
  `GITHUB_TOKEN`. GitHub does not start workflows from events made with
  that token, so the PR can sit with no checks and a BLOCKED merge state.
  This is not a test failure: a maintainer closing and reopening the PR
  starts CI; the lasting fix (an App or fine-grained token passed to the
  action) is a guardian change for the user.
- `CHANGELOG.md` is written by release-please in its own style and is
  listed in `.prettierignore`. Never format or hand-edit it; a format
  failure on it means the ignore entry was lost.

## Orchestrating factory agents (callers)

- The agents of `.claude/agents/*.md` are project subagents: spawn them
  by name (`subagent_type`). Spawn writers with worktree isolation, then
  rename the generated branch to the task's branch name. Agent
  definitions load when the session starts: after a change to
  `.claude/agents/`, start a new session before relying on it. The harness locks the
  worktree of a finished subagent so it can be resumed: unlock it before
  `git worktree remove`, and only once nothing in it is unpushed.
- Context budget: 150k tokens per agent (user, 2026-11-28; this
  overrides the default in `loop.md`). Put it in every prompt. Watch the
  usage the harness reports and tell an agent near the cap to stop at a
  clean pushed point; a fresh agent takes the rest. Size steps so one
  agent fits: implementation, then a separate after-push agent, worked
  better on lot 4 than one agent for both.
- A message to a running agent is read at its next tool call, so a
  "do not push" can arrive after the push. While a step's scope may still
  change, brief it with delivery `local`; switch to `pr` once the scope
  is settled.
- An agent stopped by a usage limit keeps its transcript: resume it with
  a message once the limit resets, rather than spawning a new one, unless
  it was already near its budget.
- The scratchpad is cleared when the session restarts. Anything a later
  agent needs (reply drafts, the list of pending threads, poll scripts)
  goes into the hand-back report itself, not only as a scratchpad path.
- Stacked PRs: if the parent PR merges while the child is in progress,
  the child fetches and rebases onto `origin/main` (the profile's base
  branch, which now holds the parent), drops the commits now
  upstream and the "Depends on #N" line, and goes through the gate again.
- What counts as an `.env` variable for the merge exceptions: one listed
  in `.env.example` or read through the API's env schema
  (`crates/bosco-api/src/config.rs`). An optional build-time setting with a safe
  default, documented nowhere for installers, is not one; say in the PR
  body that you removed it.

## Behaviour baseline

No validator corpus here; the equivalent baseline is the OpenAPI contract and
the data shape:

- Corpus: the test suite itself is not a baseline. The baseline is
  committed (Rust migration plan, R0) and checked in CI:
  (1) `apps/api/openapi.json`, key-sorted, checked by `pnpm openapi:check`;
  (2) `baseline/schema.sql`, the normalised `pg_dump --schema-only` of a
    database built from empty (core migrations, demo seed, every registered
    module set up), and (3) `baseline/gdpr-export-demo.json`, the GDPR
    export of seed person 4; both checked by
    `apps/api/test/baseline/baseline.integration.test.ts`, which the
    black-box suite runs against the Rust binary in `pnpm test:integration`. See `openwiki/workflows/behaviour-baseline.md`.
- Regenerate on a ref: `pnpm baseline:update` (it builds the openapi binary
  and runs the baseline test through the black-box runner,
  `apps/api/scripts/blackbox.mjs`; needs Docker and the root `.env`), then `git diff -- apps/api/openapi.json baseline/`. To
  compare two refs, run it in a worktree of each and diff the three files;
  a diff not explained by the change is a regression.
- Output to compare: one line per element, in definition order, with a set key
  of `path + method` (OpenAPI) or `table.column + constraint` (schema).
- Secondary metric: workspace test pass rates printed by `pnpm test --
  --reporter=verbose` per workspace.
