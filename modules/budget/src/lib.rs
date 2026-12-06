//! The budget module: the yearly budget of each team a manager owns, in three lines (headcount,
//! licences, expenses), each allocated and then planned or spent. Team figures: no salary per
//! person. The rows are the writing manager's data: the GDPR export holds them when that
//! manager exports themselves. Stored in plaintext in the module's schema. It reaches the core
//! through its [`CoreContract`] only, and its rows through its own [`ModuleDatabase`].

mod common;
mod expenses;
mod gdpr;
mod licences;
mod positions;
mod routes;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleMigrations, ModuleRight, PersonId,
};
use serde_json::Value;
use sqlx::PgConnection;

pub use routes::BudgetApi;

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "budget",
    version: "0.0.1",
    // People, for the teams the manager owns and their headcount.
    rights: &[ModuleRight::PeopleRead],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[("0000_budget", include_str!("../migrations/0000_budget.sql"))],
    },
    // Teams never change owner in the core, so rows keyed by team need no handover event.
    events: &[],
    jobs: &[],
    // No retention on financial plans.
    purge: false,
};

/// The module, as `bosco-api` registers it.
pub struct Budget;

pub static BUDGET: Budget = Budget;

impl Module for Budget {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        routes::router(db)
    }

    /// The rows the manager wrote, when they export themselves; nothing for anyone else.
    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(gdpr::export(person, core, db))
    }

    /// Erasing a manager deletes every row they wrote: their teams go with them in the core,
    /// and a team has one owner. Idempotent. Free text naming someone is not searched.
    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            sqlx::query(
                "with allocations as (delete from allocation where manager_id = $1), \
                 positions as (delete from position where manager_id = $1), \
                 licences as (delete from licence where manager_id = $1) \
                 delete from expense where manager_id = $1",
            )
            .bind(person.0)
            .execute(connection)
            .await?;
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
        assert_eq!(MANIFEST.schema(), "module_budget", "schema");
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
