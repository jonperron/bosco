//! The feeds module (veille): a manager follows the RSS, Atom or JSON feeds they pick and reads
//! the new items in Bosco. Feeds are personal. The core fetches them behind its SSRF guard
//! (right `fetch`); this module parses them, keeps the items as plain text and refreshes each
//! feed every hour on the job queue (right `jobs`). Public content, in plaintext in the
//! module's schema; the feed list is the manager's own data (GDPR export and erasure). It
//! reaches the core through its [`CoreContract`] only.

mod items;
mod jobs;
mod parse;
mod reply;
mod routes;
mod store;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleMigrations, ModuleRight, PersonId,
};
use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::PgConnection;
use time::OffsetDateTime;

pub use routes::FeedsApi;

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "feeds",
    version: "0.0.1",
    // Jobs for the hourly refresh; fetch for the core's guarded HTTP GET.
    rights: &[ModuleRight::Jobs, ModuleRight::Fetch],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[
            ("0000_feeds", include_str!("../migrations/0000_feeds.sql")),
            (
                "0001_scheduled_generation",
                include_str!("../migrations/0001_scheduled_generation.sql"),
            ),
        ],
    },
    // Nothing about the people managed: no handover.
    events: &[],
    jobs: &[jobs::REFRESH],
    // Read items; every refresh also drops read items past 90 days.
    purge: true,
};

/// The module, as `bosco-api` registers it.
pub struct Feeds;

pub static FEEDS: Feeds = Feeds;

#[derive(Serialize)]
struct ExportedFeed {
    url: String,
    title: String,
}

impl Module for Feeds {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        routes::router(db)
    }

    /// The feeds the manager follows (URL and title), when they export themselves; not the
    /// items, public copies. Nothing for anyone else.
    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(async move {
            if person != core.manager_id() {
                return Ok(None);
            }
            let feeds: Vec<(String, String)> = sqlx::query_as(
                "select url, title from feed where manager_id = $1 order by created_at, id",
            )
            .bind(person.0)
            .fetch_all(db.pool())
            .await?;
            let feeds: Vec<ExportedFeed> = feeds
                .into_iter()
                .map(|(url, title)| ExportedFeed { url, title })
                .collect();
            Ok(Some(serde_json::json!({ "feeds": feeds })))
        })
    }

    /// Erasing a manager deletes their feeds, and so their items. Idempotent.
    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            sqlx::query("delete from feed where manager_id = $1")
                .bind(person.0)
                .execute(connection)
                .await?;
            Ok(())
        })
    }

    fn run_job<'a>(
        &'a self,
        name: &'a str,
        data: &'a Map<String, Value>,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(jobs::run(name, data, core, db))
    }

    /// Read items dated before `older_than` (and at least 90 days old); unread ones stay until
    /// the per-feed cap.
    fn purge<'a>(
        &'a self,
        older_than: OffsetDateTime,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<u64, ModuleError>> {
        Box::pin(async move { Ok(store::purge_read(db.pool(), older_than).await?) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_checks_and_embeds_every_migration() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_feeds", "schema");
        let journal: Value = serde_json::from_str(MANIFEST.migrations.journal).unwrap();
        let tags: Vec<&str> = journal["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["tag"].as_str().unwrap())
            .collect();
        let embedded: Vec<&str> = MANIFEST.migrations.files.iter().map(|f| f.0).collect();
        assert_eq!(embedded, tags, "every journal migration is embedded");
    }
}
