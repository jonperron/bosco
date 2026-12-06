//! The feeds module on the Rust API, end to end: its routes, the rights rows (owner, another
//! manager, no session), the limits, the hourly refresh on the job queue (dedup by guid,
//! conditional fetch, auto-pause), the purge and the GDPR hooks. Against the compose Postgres,
//! one throwaway database per scenario, and a local feed server on loopback.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test feeds`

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
mod refresh;
mod rights;
mod routes;
