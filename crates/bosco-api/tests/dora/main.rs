//! The dora module on the Rust API, end to end: ingest tokens, the CI pushes (valid, unknown and
//! revoked tokens, upserts, refused fields), the metrics on a known fixture, the rights rows
//! (owner, another manager, no session), and the GDPR hooks. Against the compose Postgres, one
//! throwaway database per scenario.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test dora`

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
mod ingest;
mod metrics;
mod tokens;
