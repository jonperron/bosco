---
type: convention
title: "Conventions: factory loop, worktrees and merging"
description: Summary of how changes are made in Bosco by humans and agents, with links to the authoritative files for subagents, the quality loop, worktrees, commit messages, reviewer routing and merge rules.
tags: [conventions, workflow, agents, git, review]
sources:
  - id: openwiki-source-a223d595ac448af9ecf5873f
    resource: repo://.claude/agents/issue-driver.md
  - id: openwiki-source-2e250fd31a430ca08d8c2020
    resource: repo://.claude/factory/loop.md
  - id: openwiki-source-3b8afd6a09547a6a87c1516c
    resource: repo://.claude/factory/project.md
  - id: openwiki-source-1d88e7cbe3ea4e10c8dd10c3
    resource: repo://.claude/rules/commit-messages.md
  - id: openwiki-source-f321617845759e679ff8cea7
    resource: repo://.claude/rules/testing.md
  - id: openwiki-source-a2371d6362e5db4bc834ad03
    resource: repo://CLAUDE.md
generated: { by: "claude-code", at: "2026-12-08T06:32:38.689Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-08T06:32:38.689Z
---

# Conventions: factory loop, worktrees and merging

This page is a map, not the rulebook. The authoritative texts are:

| File | Covers |
| --- | --- |
| `CLAUDE.md` | Project overview, principles, subagents to run per task |
| `.claude/factory/loop.md` | The shared quality loop, the after-push phase, reports |
| `.claude/factory/project.md` | Repo profile: gate, worktree setup, routing, bot reviewer, merging, baseline |
| `.claude/rules/coding-style.md`, `testing.md`, `commit-messages.md` | Code, test and commit rules |
| `.claude/agents/*.md` | Definitions of the reviewer and factory subagents |
| `CONTRIBUTING.md` / `CONTRIBUTING.fr.md` | The same essentials for human contributors |

When a rule here and one of those files disagree, the file wins.

## Subagents per task

`CLAUDE.md` asks every task to run, in order: the routed reviewer
(`backend-reviewer` for backend files, `frontend-reviewer` for frontend
files), then `build`, `linter` and `test` once the reviewer has no CRITICAL
or MAJOR finding. Crypto, OIDC, rights or dependency changes add
`security`; authentication changes (sign-in, sessions, the session guard,
rights checks) get two independent security reviews; behaviour or API changes end with `docs-sync`. For multi-issue
work, factory agents (`issue-driver`, `pr-consolidator`, `pr-rebaser`,
`bot-review-responder`, `behaviour-differ`) take over. The reviewer routing
table in `project.md` maps changed paths to reviewers; docs-only changes need
none.

## The quality loop (summary)

From `loop.md`: change, run the gate, run the routed reviewers, fix
CRITICAL/MAJOR findings (or disprove them with evidence), and repeat, at
most five rounds. Bug fixes and behaviour changes start with a test seen
failing on the old code. After the push: watch every CI check to the end,
handle the automated reviewer in exactly one round, and stop to ask on
CRITICAL findings, requests for a human, or anything that would break the
contract or the project rules. The gate commands are on
[Development workflow](../workflows/development.md).

## Worktrees and branches

- Every writer works in its own git worktree on its own branch; nobody
  edits the primary checkout, `main`, or another agent's worktree.
- `main` only moves through merged pull requests: never commit on it or
  merge into it locally.
- Fetch `origin` before using any `origin/...` ref, and again before a
  push. Rewritten branches are pushed with `--force-with-lease`, never
  plain `--force`.
- One owner per PR; branch names follow the worktree name.
- Each worktree needs its own `pnpm install`.

## Commits and PRs

- Conventional Commits in English: `type(scope): summary`, lowercase,
  imperative, at most 72 characters; types `feat`, `fix`, `chore`,
  `refactor`, `test`, `docs`. The type drives release-please versioning.
- One commit per logical change, each one building; one PR per step
  (component or feature slice), stacked when steps depend on each other.
- A new dependency states its licence; GPL, AGPL and SSPL are refused.
- Test fixtures stay anonymous.

## Automated review

No automated review bot runs at the moment (`project.md`, Automated PR
reviewer). When one does, every comment is verified against the code, real
findings are fixed in one pass, and each comment gets a reply.

Keep a PR at 50 changed files or fewer, with migrations in their own PR
ahead of the API and UI that use them.

## Merging

- Who merges: every orchestrator merges the PRs it opened or drove (the
  main session its own; an agent in `pr` mode, such as `issue-driver`,
  `pr-consolidator`, `pr-rebaser` or `bot-review-responder`, the PR it was
  given) instead of handing a ready PR back; only an auto-merge exception
  goes to the user, and a PR another orchestrator owns is never merged.
  Stacked PRs merge in order, the child retargeted to `main` first.
- Merge only when every check on the head finished with SUCCESS, SKIPPED or
  NEUTRAL, no review thread is unanswered, the branch contains
  `origin/main` (fetched right before), and `mergeStateStatus` is neither
  `DIRTY` nor `BLOCKED`. The merge runs as its own command,
  never chained after a wait script.
- Method: always `gh pr merge --rebase` (the `main` ruleset requires a
  linear history).
- Never auto-merged, always left to the user: PRs touching the "guardians"
  (`.github/` workflows, hooks, `.claude/factory/`, `.claude/rules/`, root
  manifests with runtime dependency changes, Docker base image), open security or architecture findings,
  destructive migrations, changes that break existing installs, or PRs
  that would settle an open planning decision.

## Behaviour baseline

To prove what a change did, the factory compares, between two refs, the
committed baseline: the sorted OpenAPI contract (`apps/api/openapi.json`),
the schema of a database built from empty with every registered module set
up (`baseline/schema.sql`, `pg_dump --schema-only`), and the GDPR export of
seed person 4 (`baseline/gdpr-export-demo.json`), with the read-only
`behaviour-differ` agent (`project.md`, Behaviour baseline). CI checks the
three files; `pnpm baseline:update` regenerates them. See
[OpenAPI contract flow](../architecture/openapi-contract.md).
