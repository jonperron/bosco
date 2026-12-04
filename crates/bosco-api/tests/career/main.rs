//! The career module's 1:1s, profile and objectives on the Rust API, end to end (lot R5 step
//! 4a; ports scenarios of `apps/api/test/modules/career-one-on-ones`, `career-profile` and
//! `career-objectives` integration tests). Career is not registered yet (Nest serves it until
//! step 4c): each scenario mounts it in its own test app. Against the compose Postgres, one
//! throwaway database per scenario; the ciphertext cross-check runs Node (needs `pnpm install`).
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test career`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;
mod create_erase_race;
mod fixture;
mod gdpr;
mod growth;
mod growth_rights;
mod objectives;
mod objectives_links;
mod one_on_ones;
mod one_on_ones_archived;
mod one_on_ones_stored;
mod paths;
mod paths_erase_race;
mod paths_gdpr;
mod paths_rights;
mod plan_builder;
mod plan_builder_races;
mod plan_builder_rights;
mod rights;
mod training;
mod training_charge;
mod training_rights;
