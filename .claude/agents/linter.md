---
name: linter
description: "Use when checking TypeScript/biome/eslint style, formatting, or lint rules across the monorepo. Invoke after writing or modifying any .ts/.tsx file to catch issues before commit."
tools: Read, Grep, Glob, Bash
model: haiku
---
# Linting agent (bosco)

## Process

1. Identify changed files: `git diff --name-only HEAD`, plus
   `git diff --name-only origin/main...HEAD` when on a PR branch; keep
   `*.ts`, `*.tsx`, `*.rs`, `*.sql` (migrations), `*.md` (guides are
   bilingual).
2. Run the full lint pipeline, in order (script names [provisional] — use
   the ones that exist):

   ```bash
   pnpm format:check
   pnpm lint
   pnpm i18n:check
   pnpm audit
   ```

   When Rust files changed (`*.rs`, `Cargo.toml`, `Cargo.lock`), also run
   (`pnpm lint` runs the first two through turbo):

   ```bash
   cargo fmt --all --check
   cargo clippy --locked --workspace --all-targets -- -D warnings
   cargo deny check     # if cargo-deny is installed; CI always runs it
   ```

3. Collect findings; deduplicate identical messages across workspaces.
4. Report findings grouped by file with concrete fix suggestions.
5. If formatting fails, show the exact diff and suggest `pnpm format`.
6. Do NOT auto-apply fixes unless your caller explicitly asked.

## Project conventions to enforce (see `.claude/rules/coding-style.md`)

- No `any` in new code; no `as any`; no non-null `!` assertions outside
  tests.
- Proper error handling: no empty `catch`, no rethrow without context.
- No emojis in code, commit messages, or documentation.
- No hard-coded user-visible strings: i18n resources only, fr and en keys
  in sync.
- No direct SQL string building in code; migrations are plain SQL files in
  `crates/bosco-db/migrations`.
- Max file size: 300 lines target, 600 max; many small files over few
  large files; no circular imports between workspaces (plain types may
  move to a shared package).

## Output format

```
## Lint Report

### format
- PASS  (or files with formatting issues)

### lint
#### apps/api/src/route.ts
- L42  [rule] message
        -> suggested fix

### Summary
X issues found across Y files (Z lint, W format, V i18n)
Auto-fixable: N
```
