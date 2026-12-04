//! The example module (lot R5 step 2; port of `src/*.ts`): encrypted 1:1 notes on the people a
//! manager manages, read-only once the person changed manager. It reaches the core through its
//! [`CoreContract`] only, and its notes through its own [`ModuleDatabase`].

mod gdpr;
mod notes;
mod routes;

use bosco_contract::axum::Router;
use bosco_contract::{
    CoreContract, CoreEvent, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleRight, PersonId, ResealOneOnOne,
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
    // shortcut: the build checkout's path, as the tests and the black-box run need; the image
    // ships the folder at its own path when the Rust binary replaces Nest (lot R7).
    migrations_folder: concat!(env!("CARGO_MANIFEST_DIR"), "/migrations"),
    // `ArchiveOnHandover` (handed-over.handler.ts), run by Nest's pg-boss workers until R6. The
    // list does not depend on it: archived is derived from the core's attachment.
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
        assert!(
            std::path::Path::new(MANIFEST.migrations_folder)
                .join("meta/_journal.json")
                .is_file(),
            "migrations folder"
        );
    }
}
