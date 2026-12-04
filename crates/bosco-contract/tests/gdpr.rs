//! GDPR export through `bosco-contract`, against the compose Postgres:
//! one passing and one failing case per refusal (port of `apps/api/test/gdpr/`).
// Helpers outside #[test] fns abort the test on a failed step too.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use bosco_contract::{
    GdprCall, GdprError, GdprService, GdprSubject, ManagerContext, PersonId, RightsError,
    RightsService,
};
use common::fixture::{Actor, Fixture, build_fixture, hand_over};
use common::with_migrated_pool;
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn manager(pool: &PgPool, fixture: &Fixture, actor: Actor) -> ManagerContext {
    fixture
        .manager(&RightsService::new(pool.clone(), false), actor)
        .await
        .unwrap()
}

async fn subject(pool: &PgPool, fixture: &Fixture, actor: Actor, person: PersonId) -> GdprSubject {
    let rights = RightsService::new(pool.clone(), false);
    let manager = manager(pool, fixture, actor).await;
    GdprSubject::resolve(&rights, &manager, person)
        .await
        .unwrap()
}

async fn no_modules(_: GdprCall) -> Result<Map<String, Value>, GdprError> {
    Ok(Map::new())
}

/// `(action, actor, subject)` of every audit entry, oldest first.
async fn audit(pool: &PgPool) -> Vec<(String, Option<Uuid>, Option<Uuid>)> {
    sqlx::query_as(
        "select action, actor_person_id, subject_person_id from core.audit_log order by occurred_at, id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn the_current_manager_exports_with_the_module_section_and_an_audit_entry() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let current = fixture.person(Actor::Current);
        let subject = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let export = GdprService::new(pool.clone())
            .export(&subject, |call| async move {
                assert_eq!(
                    call.actor,
                    Some(current),
                    "the module step gets the exporter"
                );
                assert_eq!(call.person, fixture.target, "and the exported person");
                Ok(Map::from_iter([(
                    "notes".to_owned(),
                    json!({ "notes": [] }),
                )]))
            })
            .await
            .unwrap();
        assert_eq!(export.person.id, fixture.target.0, "the person exported");
        assert!(
            export.owned_teams.is_empty(),
            "owned teams only for oneself"
        );
        // A Value sorts its keys: the order is the serialised text's.
        let text = serde_json::to_string(&export).unwrap();
        let positions: Vec<usize> = [
            "exportedAt",
            "person",
            "account",
            "managerAttachments",
            "teamMemberships",
            "ownedTeams",
            "auditEntries",
            "modules",
        ]
        .iter()
        .map(|key| text.find(&format!("\"{key}\":")).unwrap())
        .collect();
        assert!(
            positions.is_sorted(),
            "Nest's keys, in Nest's order: {text}"
        );
        let document = serde_json::to_value(&export).unwrap();
        assert_eq!(
            document["modules"],
            json!({ "notes": { "notes": [] } }),
            "module section"
        );
        assert_eq!(
            audit(&pool).await,
            [("export".to_owned(), Some(current.0), Some(fixture.target.0))],
            "one export entry, by the exporter, about the person"
        );
    })
    .await;
}

#[tokio::test]
async fn a_manager_exports_themselves_with_their_activity() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let me = manager(&pool, &fixture, Actor::Other).await;
        let export = GdprService::new(pool.clone())
            .export(&GdprSubject::Myself(me.clone()), no_modules)
            .await
            .unwrap();
        assert_eq!(export.person.id, me.person_id().0, "their own person");
        assert!(export.account.is_some(), "their own account");
    })
    .await;
}

#[tokio::test]
async fn export_is_refused_to_anyone_but_the_current_manager() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        for actor in [Actor::Previous, Actor::Other, Actor::NPlus2] {
            let manager = manager(&pool, &fixture, actor).await;
            let refused = GdprSubject::resolve(&rights, &manager, fixture.target).await;
            assert!(
                matches!(refused, Err(RightsError::NotFound)),
                "{}: 404 NOT_MANAGED",
                actor.name()
            );
        }
    })
    .await;
}

#[tokio::test]
async fn a_proof_gone_stale_by_a_handover_exports_nothing() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let service = GdprService::new(pool.clone());
        let export_proof = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let current = fixture.person(Actor::Current).0;
        hand_over(&pool, fixture.target.0, current, "other@example.test").await;
        let exported = service.export(&export_proof, no_modules).await;
        assert!(
            matches!(exported, Err(GdprError::NotManaged)),
            "export: 404"
        );
        assert!(audit(&pool).await.is_empty(), "no audit entry");
    })
    .await;
}

#[tokio::test]
async fn a_failing_module_export_writes_no_audit_entry() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let subject = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let exported = GdprService::new(pool.clone())
            .export(&subject, |_| async { Err(GdprError::ErasureIncomplete) })
            .await;
        assert!(exported.is_err(), "the module's error comes out");
        assert!(
            audit(&pool).await.is_empty(),
            "no export entry without the export"
        );
    })
    .await;
}
