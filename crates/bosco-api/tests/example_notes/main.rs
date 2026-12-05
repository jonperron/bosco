//! The example-notes module on the Rust API, end to end (port of
//! `apps/api/test/modules/example-notes.integration.test.ts`): it reads people through the
//! contract only, stores 1:1 notes encrypted under the frozen purposes (one TypeScript sealed opens
//! here and the other way round), derives archived from the core's attachment, and
//! ONE_ON_ONE_SHARING decides who reads archived ones. Its GDPR export and erase hooks too.
//! Against the compose Postgres, one throwaway database per scenario; the cross-checks run
//! Node (needs `pnpm install`).
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test example_notes`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[path = "../common/mod.rs"]
mod common;
mod fixture;
mod lifecycle;
mod notes;
mod sharing;

use bosco_api::modules::REGISTERED_MODULES;

#[test]
fn registered_modules_list_example_notes() {
    assert!(
        REGISTERED_MODULES
            .iter()
            .any(|module| module.manifest().name == "example-notes"),
        "registered"
    );
}
