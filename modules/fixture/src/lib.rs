//! The test-only fixture module (lot R5 step 5; port of `src/*.ts`): it proves the module
//! framework. It reads people through its [`CoreContract`] and rows of its own table, keeps notes
//! encrypted through the contract, exports them through its GDPR hook and erases them. Never
//! registered in the app: only `bosco-api`'s tests mount it, as Nest's tests passed
//! `fixtureModule` to `createApp`.

mod routes;

use bosco_contract::axum::Router;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use bosco_contract::{
    ContractError, CoreContract, CoreEvent, Module, ModuleDatabase, ModuleError, ModuleEvent,
    ModuleFuture, ModuleManifest, ModuleMigrations, ModuleRight, PersonId,
};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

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
    // [`Module::handle_event`] and [`Module::run_job`] record what they saw ([`FIXTURE_RUNS`]).
    events: &[CoreEvent::PersonHandedOver],
    jobs: &["record"],
    purge: false,
};

/// What a handler saw, with the people its contract reached; the tests read it (Nest's
/// `FixtureRun`).
#[derive(Debug, Clone, PartialEq)]
pub struct FixtureRun {
    /// `event` or `job`.
    pub kind: &'static str,
    pub input: Value,
    /// Ids of the people the bound manager manages, from the contract.
    pub listed: Vec<String>,
    /// The contract's answer for the person the input names.
    pub found: Option<String>,
}

/// Every run so far, in order (Nest's `fixtureRuns`).
pub static FIXTURE_RUNS: Mutex<Vec<FixtureRun>> = Mutex::new(Vec::new());

/// Fails the next N runs, to prove retries; the tests set it (Nest's `fixtureFailures`).
pub static FIXTURE_FAILURES: AtomicU32 = AtomicU32::new(0);

/// Nest's `record`: a planned failure, or what the contract reaches, recorded.
async fn record(
    kind: &'static str,
    input: Value,
    person_id: Option<&Value>,
    core: &CoreContract,
) -> Result<(), ModuleError> {
    let planned = FIXTURE_FAILURES.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
        left.checked_sub(1)
    });
    if planned.is_ok() {
        return Err(ModuleError::Other("fixture: planned failure".to_owned()));
    }
    let listed = core
        .people()
        .await?
        .into_iter()
        .map(|person| person.id.0.to_string())
        .collect();
    // Nest's `find` answers null for a string that is not a lowercase uuid.
    let person = person_id.and_then(Value::as_str).and_then(|id| {
        Uuid::parse_str(id)
            .ok()
            .filter(|uuid| uuid.to_string() == id)
    });
    let found = match person {
        Some(person) => core
            .find_person(PersonId(person))
            .await?
            .map(|found| found.id.0.to_string()),
        None => None,
    };
    FIXTURE_RUNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(FixtureRun {
            kind,
            input,
            listed,
            found,
        });
    Ok(())
}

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

    /// `person.handed-over` (Nest's `HandedOverHandler`): records the event.
    fn handle_event<'a>(
        &'a self,
        event: &'a ModuleEvent,
        core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            let ModuleEvent::PersonHandedOver(handed_over) = event;
            let input = json!({
                "personId": handed_over.person_id.to_string(),
                "previousManagerId": handed_over.previous_manager_id.to_string(),
                "newManagerId": handed_over.new_manager_id.to_string(),
            });
            let person = input.get("personId").cloned();
            record("event", input, person.as_ref(), core).await
        })
    }

    /// `record` (Nest's `RecordJob`): records the job's data.
    fn run_job<'a>(
        &'a self,
        _name: &'a str,
        data: &'a Map<String, Value>,
        core: &'a CoreContract,
        _db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            let input = Value::Object(data.clone());
            record("job", input, data.get("personId"), core).await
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
