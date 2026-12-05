//! The example module (lot R5 step 2; port of `src/*.ts`): encrypted 1:1 notes on the people a
//! manager manages, read-only once the person changed manager. It reaches the core through its
//! [`CoreContract`] only, and its notes through its own [`ModuleDatabase`].

mod gdpr;
mod notes;
mod routes;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, CoreEvent, Module, ModuleDatabase, ModuleError, ModuleEvent, ModuleFuture,
    ModuleManifest, ModuleMigrations, ModuleRight, PersonId, ResealOneOnOne,
};
use serde_json::Value;
use sqlx::PgConnection;

pub use routes::NotesApi;

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "example-notes",
    version: "0.0.1",
    rights: &[
        ModuleRight::PeopleRead,
        ModuleRight::Crypto,
        ModuleRight::EventsSubscribe,
    ],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[("0000_notes", include_str!("../migrations/0000_notes.sql"))],
    },
    // `ArchiveOnHandover` (handed-over.handler.ts): [`Module::handle_event`]. The list does not
    // depend on it: archived is derived from the core's attachment.
    events: &[CoreEvent::PersonHandedOver],
    jobs: &[],
    purge: false,
};

/// The module, as `bosco-api` registers it.
pub struct ExampleNotes;

pub static EXAMPLE_NOTES: ExampleNotes = ExampleNotes;

impl Module for ExampleNotes {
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

    /// `person.handed-over` (Nest's `ArchiveOnHandover`): archives the previous manager's notes
    /// on the person.
    fn handle_event<'a>(
        &'a self,
        event: &'a ModuleEvent,
        _core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            let ModuleEvent::PersonHandedOver(handed_over) = event;
            notes::archive_handed_over(
                db.pool(),
                handed_over.person_id,
                handed_over.previous_manager_id,
            )
            .await?;
            Ok(())
        })
    }

    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move { gdpr::erase(person, connection).await })
    }

    fn note_handover_subjects<'a>(
        &'a self,
        author: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<Vec<PersonId>, ModuleError>> {
        Box::pin(async move { gdpr::handover_subjects(author, connection).await })
    }

    fn note_handover_reencrypt<'a>(
        &'a self,
        author: PersonId,
        connection: &'a mut PgConnection,
        reseal: &'a dyn ResealOneOnOne,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move { gdpr::handover_reencrypt(author, connection, reseal).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_what_the_nest_manifest_declares() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_example_notes", "schema");
        let rights: Vec<&str> = MANIFEST.rights.iter().map(|right| right.as_str()).collect();
        assert_eq!(
            rights,
            ["people:read", "crypto", "events:subscribe"],
            "rights"
        );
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
