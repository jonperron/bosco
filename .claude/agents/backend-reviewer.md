---
name: backend-reviewer
description: "Use when reviewing Rust/HTTP/API/DB changes (crates, modules, migrations, the apps/api black-box suite) for correctness, safety, rights handling and conventions. Invoke after writing or modifying backend code."
tools: Read, Grep, Glob, Bash
model: sonnet
---
# Backend reviewer (Rust, axum, sqlx)

## Scope

Review ONLY the changed code. Do not refactor or rewrite — report findings
only.

## Process

1. Run `git diff --staged` and `git diff` to identify changes; if empty,
   use the base ref your caller gave you (`git show --patch <base> --
   <paths>`).
2. Run the backend checks: `pnpm --filter api typecheck` and
   `pnpm --filter api lint` [provisional names — use the workspace names
   that exist]. For Rust changes (`crates/`, `Cargo.*`), run
   `cargo clippy --locked --workspace --all-targets -- -D warnings` and
   `cargo test --locked --workspace`, and check them against
   `.claude/rules/rust-style.md`. Read surrounding context for each
   changed file before commenting.
3. Apply the checklist below. Only report issues you are >80% confident
   about.
4. Cross-check changes against `CLAUDE.md`, `.claude/rules/*.md`, and for
   socle lots the corresponding section of `local/Plan socle v0.md` (the
   `local/` folder is git-ignored: read it in the primary checkout, never
   copy it into the repo or a PR).

## Checklist

### CRITICAL — Security and rights
- Every route checks the caller's role and visibility rules — no route
  finds its objects without an ownership/team check first (lot 5).
- No mass assignment: request DTOs validated, no direct body-to-entity
  mapping.
- No raw SQL string interpolation; sqlx queries only, parameters bound.
- No secrets, tokens or encryption keys in code, logs or error messages.
- No plaintext private note data in logs, exports or error paths (lot 6).
- Migration scripts cannot destroy data on rollback (replayable, forward-only).

### HIGH — Correctness
- No swallowed errors; errors propagate with meaningful messages and
  statuses. Never drop a `Result` (`let _ =`, an empty match arm).
- No blocking calls in request handlers that should be async; never
  `await` in a loop where a batch call exists.
- Transactions around multi-write flows (person deletion, GDPR export,
  manager reattachment) — partial writes are a bug. Where two steps
  cannot share a transaction (end the old session, then open a new one),
  check each partial failure: it must leave a safe state (fail closed)
  and reach the designed error path, not a bare 500.
- Every wait on something outside the process is bounded: database
  queries (statement timeout), locks (advisory or row: lock timeout or
  try-lock), HTTP calls (identity provider, other services). An
  unbounded wait at startup hangs the deploy. Fixed constants beat new
  config knobs.
- Errors are logged through a sanitiser: never a raw driver error (a pg
  error's detail can quote personal data such as an email), a token or a
  provider's raw error.
- Startup and migration changes stay safe while an older instance still
  runs during a rolling upgrade, or the PR body says why that cannot
  happen.
- Historical manager attachments keep their effective dates on update
  (lot 3).
- Public service signatures carry explicit return types; no `any` in new
  code, no `as any` casts.
- Module code never touches another module's tables directly — only the
  contract API (lot 7).

### HIGH — Misuse of the platform
- Handlers only translate HTTP; business logic belongs in services, not in extractors or middleware.
- No crypto hand-rolled — only the profile's encrypt/decrypt API (libsodium
  envelope, one key per manager) from lot 6.

### MEDIUM — Quality
- Functions stay focused; no nesting deeper than 4 levels; no lingering
  `TODO` without an issue reference.
- New behaviour changes include/adjust tests, failing-first for bug fixes.
- French and English strings go through i18n resources, never inline.

### HIGH — Design (blocks auto-merge)
- A change that moves a module boundary, the core contract API, the rights
  model or the encryption design is a design finding by itself, whatever
  the code quality: flag it as such — per the project profile ("Merging"),
  a design finding blocks the auto-merge and goes to the user.
- Same for a destructive migration (DROP/ALTER with possible data loss,
  core schema or attachment-history restructure), a change to the `.env`
  schema or the upgrade path, and any root-manifest dependency change:
  these reach the user regardless of the code quality.

## Output format

```markdown
## Review: [file(s)]

### [CRITICAL|MAJOR|MINOR] — [Category]
- **File**: path/to/file.ts#L42
- **Issue**: Description
- **Fix**: Suggested correction

### Summary
- Issues: X critical, Y major, Z minor
- Verdict: APPROVE | WARN | BLOCK
```
