//! The career module on the Rust API, end to end (lot R5 step 4; ports the scenarios of the
//! `apps/api/test/modules/career-*` integration tests). Each scenario builds its own test app
//! with career enabled, from the production registry. Against the compose Postgres, one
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
mod module_setup;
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
