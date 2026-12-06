//! The surveys module (functional module 3): a manager asks the people they manage a few
//! questions; each person gets a unique link by mail and answers on a public page, without an
//! account. Answers are anonymous (no link from an answer to its person) and shown aggregated
//! once the survey is closed with 5 or more; the manager sees counts, never who answered.
//! Stored in plaintext in the module's schema. It reaches the core through its [`CoreContract`]
//! only.

mod gdpr;
mod jobs;
mod model;
mod public;
mod results;
mod routes;
mod store;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleMigrations, ModuleRight, PersonId,
};
use serde_json::{Map, Value};
use sqlx::PgConnection;
use time::OffsetDateTime;

pub use public::SurveysPublicApi;
pub use routes::SurveysApi;

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "surveys",
    version: "0.0.1",
    // People to pick recipients; jobs and mail to send the links; public for the answer page.
    rights: &[
        ModuleRight::PeopleRead,
        ModuleRight::Jobs,
        ModuleRight::Mail,
        ModuleRight::Public,
    ],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[(
            "0000_surveys",
            include_str!("../migrations/0000_surveys.sql"),
        )],
    },
    // A handed-over person's link works until the survey closes: no event needed.
    events: &[],
    jobs: &[jobs::SEND, jobs::REMIND],
    purge: true,
};

/// The module, as `bosco-api` registers it.
pub struct Surveys;

pub static SURVEYS: Surveys = Surveys;

impl Module for Surveys {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        routes::router(db)
    }

    fn public_routes(&self, db: ModuleDatabase) -> Router {
        public::router(db)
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

    fn run_job<'a>(
        &'a self,
        name: &'a str,
        data: &'a Map<String, Value>,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move { jobs::run(name, data, core, db).await })
    }

    /// Closed surveys, with their recipients and answers; open and draft ones stay.
    fn purge<'a>(
        &'a self,
        older_than: OffsetDateTime,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<u64, ModuleError>> {
        Box::pin(async move { Ok(store::purge_closed(db.pool(), older_than).await?) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_checks_and_embeds_every_migration() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_surveys", "schema");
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
