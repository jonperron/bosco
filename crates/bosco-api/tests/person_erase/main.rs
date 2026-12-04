//! `DELETE /api/people/{id}` on the Rust API, end to end (port of
//! `apps/api/test/gdpr/person-erase.integration.test.ts`, `person-erase-reencrypt` and
//! `local-self-erasure`): refusals, the core and every module erased (enabled or not), a module
//! failure rolling back, the per-statement bound, a note create racing the erasure, the 1:1
//! note handover and local mode. Against the compose Postgres, one throwaway database per scenario;
//! the handover route needs `pnpm install` (pg-boss creates the module queue).
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test person_erase`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;
#[path = "../example_notes/fixture.rs"]
#[allow(dead_code)]
mod fixture;

mod handover;
mod local;
mod notes_race;
mod refusals;
mod setup;
