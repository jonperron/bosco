//! The tasks module (functional module 2): the manager's own tasks, optionally linked to a
//! person they manage, dated or not, with an optional time slot. Only the author ever sees a
//! task. Stored in plaintext in the module's schema, like career objectives. It reaches the
//! core through its [`CoreContract`] only, and its tasks through its own [`ModuleDatabase`].

mod body;
mod gdpr;
mod routes;
mod store;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleMigrations, ModuleRight, PersonId,
};
use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;

pub use routes::TasksApi;

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "tasks",
    version: "0.0.1",
    // People, to link a task to a person the author manages and show their name.
    rights: &[ModuleRight::PeopleRead],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[("0000_tasks", include_str!("../migrations/0000_tasks.sql"))],
    },
    // A handed-over person needs no event: "former report" is derived from the core's
    // attachment on every read.
    events: &[],
    jobs: &[],
    purge: true,
};

/// The module, as `bosco-api` registers it.
pub struct Tasks;

pub static TASKS: Tasks = Tasks;

impl Module for Tasks {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        routes::router(db)
    }

    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(async move { gdpr::export(person, core, db).await.map(Some) })
    }

    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move { gdpr::erase(person, connection).await })
    }

    /// Done tasks finished before `older_than`; open tasks stay whatever their age.
    fn purge<'a>(
        &'a self,
        older_than: OffsetDateTime,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<u64, ModuleError>> {
        Box::pin(async move { Ok(store::purge_done(db.pool(), older_than).await?) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_checks_and_embeds_every_migration() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_tasks", "schema");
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
