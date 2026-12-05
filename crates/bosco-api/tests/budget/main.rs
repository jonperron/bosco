//! The budget module on the Rust API, end to end: its routes, the rights rows (owner, another
//! manager, no session), a team the manager does not own, and the GDPR hooks. Against the
//! compose Postgres, one throwaway database per scenario.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test budget`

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
