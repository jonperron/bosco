//! The tasks module on the Rust API, end to end: its routes, the rights rows (author, another
//! manager, no session), the former-report link after a handover, the GDPR export and erasure,
//! and the retention purge. Against the compose Postgres, one throwaway database per scenario.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test tasks`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;
mod fixture;
mod gdpr;
mod rights;
mod routes;
