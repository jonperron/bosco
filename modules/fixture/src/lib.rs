//! The test-only fixture module (lot R5 step 5; port of `src/*.ts`): it proves the module
//! framework. It reads people through its [`CoreContract`] and rows of its own table, keeps notes
//! encrypted through the contract, exports them through its GDPR hook and erases them. Never
//! registered in the app: only `bosco-api`'s tests mount it, as Nest's tests pass
//! `fixtureModule` to `createApp`.

mod routes;

use bosco_contract::axum::Router;
use bosco_contract::{
    ContractError, CoreContract, CoreEvent, Module, ModuleDatabase, ModuleError, ModuleFuture,
    ModuleManifest, ModuleMigrations, ModuleRight, PersonId,
};
use serde_json::{Value, json};
use sqlx::{PgConnection, Row};

pub use routes::FixtureApi;

/// The fixture's migrations, embedded; also used by test-only probe modules on the same tables.
pub const MIGRATIONS: ModuleMigrations = ModuleMigrations {
    journal: include_str!("../migrations/meta/_journal.json"),
    files: &[
        ("0000_items", include_str!("../migrations/0000_items.sql")),
        ("0001_notes", include_str!("../migrations/0001_notes.sql")),
    ],
};

pub static MANIFEST: ModuleManifest = ModuleManifest {
    name: "fixture",
    version: "0.0.1",
    rights: &[
        ModuleRight::PeopleRead,
        ModuleRight::Crypto,
        ModuleRight::EventsSubscribe,
        ModuleRight::Jobs,
    ],
    migrations: MIGRATIONS,
    // Its `person.handed-over` handler and `record` job run on Nest's pg-boss workers until R6.
    events: &[CoreEvent::PersonHandedOver],
    jobs: &["record"],
    purge: false,
};

/// The module, as `bosco-api`'s tests mount it.
pub struct Fixture;

pub static FIXTURE: Fixture = Fixture;

impl Module for Fixture {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        routes::router(db)
    }

    /// The person's notes this manager can open; a note they cannot (another manager's, no key,
    /// no master key) is left out, without a trace.
    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "select purpose, ciphertext from note where person_id = $1 order by id",
            )
            .bind(person.0)
            .fetch_all(db.pool())
            .await?;
            let mut notes: Vec<String> = Vec::new();
            for row in rows {
                let ciphertext: Vec<u8> = row.try_get("ciphertext")?;
                let purpose: String = row.try_get("purpose")?;
                match core.decrypt(&ciphertext, &purpose).await {
                    Ok(text) => notes.push(String::from_utf8_lossy(text.expose_secret()).into()),
                    Err(
                        ContractError::NotDecryptable
                        | ContractError::NoManagerKey
                        | ContractError::EncryptionNotConfigured,
                    ) => {}
                    Err(other) => return Err(other.into()),
                }
            }
            Ok(Some(json!({ "notes": notes })))
        })
    }

    /// Deletes the person's notes; the items table names no one.
    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            sqlx::query("delete from note where person_id = $1")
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
    fn declares_what_the_nest_manifest_declares() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_fixture", "schema");
        let rights: Vec<&str> = MANIFEST.rights.iter().map(|right| right.as_str()).collect();
        assert_eq!(
            rights,
            ["people:read", "crypto", "events:subscribe", "jobs"],
            "rights"
        );
        assert_eq!(MANIFEST.events, [CoreEvent::PersonHandedOver], "events");
        assert_eq!(MANIFEST.jobs, ["record"], "jobs");
        assert!(!MANIFEST.purge, "no purge hook, as in Nest");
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
