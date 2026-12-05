//! The career module (lot R5 step 4; port of `src/*.ts`): 1:1s with encrypted notes, the career
//! profile and objectives (step 4a); the career paths, the growth routes (placement,
//! assessments, skills to grow), the training plan (training items, team pools), the plan
//! builder and every GDPR slice (4b): everything of career is in Rust. It reaches the core
//! through its [`CoreContract`] only, and its tables through its own [`ModuleDatabase`].
//! Registered in `bosco-api` since step 4c.

/// The columns of [`OneOnOneRow`], for `concat!`: queries stay static strings.
macro_rules! row_columns {
    () => {
        "id, person_id, manager_id, scheduled_at, private_notes, shared_summary, archived_at, \
         created_at"
    };
}

mod body;
mod career_paths;
mod career_paths_dto;
mod career_paths_routes;
mod errors;
mod gdpr;
mod growth;
mod growth_dto;
mod growth_gdpr;
mod growth_routes;
mod hold;
mod objectives;
mod objectives_routes;
mod one_on_one_rows;
mod one_on_ones;
mod one_on_ones_gdpr;
mod one_on_ones_routes;
mod plan_builder;
mod plan_builder_dto;
mod plan_builder_routes;
mod profile;
mod training;
mod training_dto;
mod training_routes;

use bosco_contract::axum::Router;
use bosco_contract::axum::extract::DefaultBodyLimit;
use bosco_contract::http::JSON_BODY_LIMIT;
use bosco_contract::{
    CoreContract, CoreEvent, Module, ModuleDatabase, ModuleError, ModuleEvent, ModuleFuture,
    ModuleManifest, ModuleMigrations, ModuleRight, PersonId, ResealOneOnOne,
};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::OpenApi;

pub use one_on_ones::{PURPOSES, archive_handed_over};

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "career",
    version: "0.1.0",
    rights: &[
        ModuleRight::PeopleRead,
        ModuleRight::Crypto,
        ModuleRight::EventsSubscribe,
    ],
    // Embedded: the binary needs no source tree. The test below checks the list against the
    // journal.
    migrations: ModuleMigrations {
        journal: include_str!("../migrations/meta/_journal.json"),
        files: &[
            (
                "0001_career_paths",
                include_str!("../migrations/0001_career_paths.sql"),
            ),
            (
                "0002_one_on_ones",
                include_str!("../migrations/0002_one_on_ones.sql"),
            ),
            (
                "0003_edited_by_nullable",
                include_str!("../migrations/0003_edited_by_nullable.sql"),
            ),
            (
                "0004_objectives",
                include_str!("../migrations/0004_objectives.sql"),
            ),
            (
                "0005_training_plan",
                include_str!("../migrations/0005_training_plan.sql"),
            ),
        ],
    },
    // `ArchiveOnHandover`: [`Module::handle_event`] runs [`archive_handed_over`].
    events: &[CoreEvent::PersonHandedOver],
    jobs: &[],
    purge: false,
};

/// The module's part of the OpenAPI document, nested under `/api/modules/career` by
/// `bosco-api`.
#[derive(OpenApi)]
#[openapi(paths(
    one_on_ones_routes::list,
    one_on_ones_routes::create,
    one_on_ones_routes::read,
    one_on_ones_routes::update,
    one_on_ones_routes::add_agenda_item,
    one_on_ones_routes::reorder_agenda,
    one_on_ones_routes::remove_agenda_item,
    one_on_ones_routes::add_action_item,
    one_on_ones_routes::set_action_item_done,
    profile::read,
    objectives_routes::list,
    objectives_routes::create,
    objectives_routes::update,
    objectives_routes::add_key_result,
    objectives_routes::update_key_result,
    objectives_routes::remove_key_result,
    objectives_routes::link,
    objectives_routes::unlink,
    career_paths_routes::list,
    career_paths_routes::create,
    career_paths_routes::read,
    career_paths_routes::rename,
    career_paths_routes::remove,
    career_paths_routes::add_level,
    career_paths_routes::reorder_levels,
    career_paths_routes::rename_level,
    career_paths_routes::remove_level,
    career_paths_routes::add_competency,
    career_paths_routes::reorder_competencies,
    career_paths_routes::rename_competency,
    career_paths_routes::remove_competency,
    career_paths_routes::read_cell,
    career_paths_routes::update_cell,
    growth_routes::read_placement,
    growth_routes::set_placement,
    growth_routes::remove_placement,
    growth_routes::list_assessments,
    growth_routes::set_assessment,
    growth_routes::remove_assessment,
    growth_routes::list_skills,
    growth_routes::set_skill,
    growth_routes::remove_skill,
    training_routes::list_items,
    training_routes::create_item,
    training_routes::update_item,
    training_routes::remove_item,
    training_routes::read_budget,
    training_routes::set_budget,
    plan_builder_routes::gap,
    plan_builder_routes::save,
))]
pub struct CareerApi;

/// The module, as `bosco-api` registers it.
pub struct Career;

pub static CAREER: Career = Career;

impl Module for Career {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        one_on_ones_routes::router()
            .merge(profile::router())
            .merge(objectives_routes::router())
            .merge(career_paths_routes::router())
            .merge(growth_routes::router())
            .merge(training_routes::router())
            .merge(plan_builder_routes::router())
            .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
            .with_state(db)
    }

    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(async move { gdpr::export(person, core, db).await.map(Some) })
    }

    /// `person.handed-over` (Nest's `ArchiveOnHandover`): archives the person's active 1:1s the
    /// previous manager wrote.
    fn handle_event<'a>(
        &'a self,
        event: &'a ModuleEvent,
        _core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            let ModuleEvent::PersonHandedOver(handed_over) = event;
            archive_handed_over(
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
        Box::pin(async move { one_on_ones_gdpr::handover_subjects(author, connection).await })
    }

    fn note_handover_reencrypt<'a>(
        &'a self,
        author: PersonId,
        connection: &'a mut PgConnection,
        reseal: &'a dyn ResealOneOnOne,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(
            async move { one_on_ones_gdpr::handover_reencrypt(author, connection, reseal).await },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_what_the_nest_manifest_declares() {
        assert_eq!(MANIFEST.check(), Ok(()), "manifest checks");
        assert_eq!(MANIFEST.schema(), "module_career", "schema");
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
