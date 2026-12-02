description: "Use when writing Rust code (crates/, the Rust backend). Covers formatting, lints, error handling and naming."
paths: "**/*.rs, **/Cargo.toml"
---
# Rust style

Mirrors [coding-style](coding-style.md) for the Rust crates under
`crates/`. The workspace `Cargo.toml` lints, `clippy.toml`, `rustfmt.toml`
and `deny.toml` enforce most of it; CI fails on any warning.

## Formatting

- `rustfmt` with the repo `rustfmt.toml`: 4-space indent (rustfmt
  default), maximum line width 100 characters.
- No trailing whitespace; zero or one blank line between items.

## Code organization

- Many small modules over few large files; 200-400 lines typical, 600 max
- One crate per concern; no dependency cycles between crates. A module
  crate never depends on another module crate or on the database crate,
  only on the contract crate (bans in `deny.toml`, lot R5).
- Every crate inherits the workspace lints: `[lints] workspace = true`.
- Handlers only translate HTTP; services carry the logic.

## Error handling

- No `unsafe` (`unsafe_code = "forbid"`).
- No `unwrap`, `expect`, `panic!` or slice indexing outside tests (clippy
  denies them; `clippy.toml` allows them in tests), and no `todo!` or
  `unimplemented!` anywhere. Return `Result` and propagate with `?`.
- Errors carry context: typed errors per crate (`thiserror`-style enums),
  mapped to meaningful HTTP statuses at the edge; no generic
  "internal error" for expected cases.
- Never swallow an error: no `let _ =` on a `Result` (clippy denies it),
  no empty match arm that drops it.
- No secrets, tokens or personal data in errors or logs.

## Naming and types

- `snake_case` for functions, variables and modules; `PascalCase` for
  types and traits; `UPPER_SNAKE_CASE` for constants and statics.
- Descriptive names; no abbreviations unless widely known.
- Immutability by default: `mut` only where needed; never mutate data that
  crosses a boundary, pass owned values or shared references.
- Request bodies deserialize into validated DTO types, never straight into
  an entity (mass assignment).

## Dependencies

- A new dependency states its licence in the commit message; `deny.toml`
  allows only Apache-2.0-compatible licences, crates.io only.
- Database access through sqlx with bound parameters; no SQL built from
  strings.
