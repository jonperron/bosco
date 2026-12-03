description: "Use when writing tests, implementing new features, or fixing bugs. Covers TDD workflow, coverage targets, and test types."
paths: "**/*.ts, **/*.tsx, **/*.rs"
---
# Testing

- TDD: Write tests first, and run them on the old code to watch them fail
- 80% minimum coverage per workspace
- Every new rule from the plan needs at least: one passing case, one
  failing case

## TDD Workflow
1. Write a failing test (Red)
2. Implement the minimum code to pass (Green)
3. Refactor for clarity and maintainability (Refactor)

## Test types
- Unit tests: isolate individual functions or modules
- Integration tests: real routes against a real compose Postgres — for
  anything touching DB, rights, crypto or modules, a mocked database does
  not count
- Rights matrix: parameterised rows over role × attachment, so a flip is
  named in the report, not silent

## Flaky tests and teardown
- A test that fails intermittently is a defect, not noise: find the root
  cause and prove the fix with repeated runs (for example 10 green runs
  in a row). A passing rerun is not a fix.
- Integration teardown: end every pool and close the app before dropping
  a throwaway database. `pool.end()` returns before its sockets close, and
  a released client can still be closing too, so drop without
  `WITH (FORCE)`: Postgres waits for the closing backends, and a leaked
  connection then fails the drop loudly. Both helpers do this
  (`packages/db/test/throwaway-database.ts`,
  `apps/api/test/auth/throwaway-database.ts`). A forced drop racing a
  closing connection raises an unhandled Postgres 57P01.
- Close clients on the failure path too (`try`/`finally`).

## Rust (`crates/`)
- Same rules, through cargo: `cargo test --workspace` (turbo's `pnpm test`
  runs the unit tests only; integration tests need the compose database
  and run in the CI rust job); coverage with `cargo llvm-cov`, same 80% floor
  per crate.
- Unit tests in a `#[cfg(test)] mod tests` next to the code; integration
  tests in the crate's `tests/`, against a real Postgres as above (no
  mocked database).
- `unwrap`, `expect`, `panic!` and indexing are allowed in tests only
  (`clippy.toml`); a failing assertion names the case it checks.
