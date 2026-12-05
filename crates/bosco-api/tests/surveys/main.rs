//! The surveys module on the Rust API, end to end: drafting, opening (one mail per recipient,
//! through the job runner and an in-process SMTP sink), the public form and its answers, the
//! counts and the 3-answer threshold, reminders, the rights rows (author, another manager, no
//! session; unknown, malformed, used and closed tokens), the GDPR export and erasure, and the
//! retention purge. Against the compose Postgres, one throwaway database per scenario.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test surveys`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;
mod fixture;
mod flow;
mod gdpr;
mod rights;
