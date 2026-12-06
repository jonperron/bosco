//! The DORA module: the five delivery metrics of each team a manager owns (deployment
//! frequency, lead time for changes, change failure rate, deployment rework rate, time to
//! restore), from the deployments and incidents CI pushes with a bearer token. Team figures
//! only: no payload field names a person. Stored in plaintext in the module's schema. It reaches
//! the core through its [`CoreContract`] only, and its rows through its own [`ModuleDatabase`].

mod common;
mod ingest;
mod metrics;
mod tokens;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleMigrations, ModuleRight, PersonId,
};
use serde_json::Value;
use sqlx::PgConnection;

pub use ingest::DoraIngestApi;
pub use metrics::DoraApi;

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "dora",
    version: "0.0.1",
    // People, for the teams the manager owns; ingest, for the CI pushes.
    rights: &[ModuleRight::PeopleRead, ModuleRight::Ingest],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[("0000_dora", include_str!("../migrations/0000_dora.sql"))],
    },
    // Teams never change owner in the core, so rows keyed by team need no handover event.
    events: &[],
    jobs: &[],
    // No retention purge in v1.
    purge: false,
};

/// The module, as `bosco-api` registers it.
pub struct Dora;

pub static DORA: Dora = Dora;

impl Module for Dora {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        metrics::router(db)
    }

    fn ingest_routes(&self, db: ModuleDatabase) -> Router {
        ingest::router(db)
    }

    /// The manager's ingest tokens (labels and dates), when they export themselves; nothing for
    /// anyone else: no deployment or incident names a person.
    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(tokens::export(person, core, db))
    }

    /// Erasing a manager deletes every row of their teams (a team has one owner). Idempotent.
    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            // Tokens first, in their own statement: it waits for any ingest holding a token row
            // (`ingest::authorize`), so the next statements, with a fresh snapshot, see the rows
            // that ingest wrote; a later ingest finds no token.
            for statement in [
                "delete from ingest_token where manager_id = $1",
                "delete from deployment where manager_id = $1",
                "delete from incident where manager_id = $1",
            ] {
                sqlx::query(statement)
                    .bind(person.0)
                    .execute(&mut *connection)
                    .await?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_checks_and_embeds_every_migration() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_dora", "schema");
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
