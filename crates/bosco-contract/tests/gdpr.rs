//! GDPR export through `bosco-contract`, against the compose Postgres:
//! one passing and one failing case per refusal (port of `apps/api/test/gdpr/`).
// Helpers outside #[test] fns abort the test on a failed step too.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use bosco_contract::{
    GdprCall, GdprError, GdprService, GdprSubject, ManagerContext, PersonExport, PersonId,
    RightsError, RightsService,
};
use bosco_db::access;
use bosco_db::person_erase::{Eraser, begin_person_erasure};
use common::fixture::{Actor, Fixture, build_fixture, hand_over, sign_in};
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

/// Whether a session waits on an advisory lock in this (throwaway) database.
async fn someone_waits_on_the_lock(pool: &PgPool) -> bool {
    sqlx::query_scalar(
        "select exists (select 1 from pg_locks where locktype = 'advisory' and not granted
         and database = (select oid from pg_database where datname = current_database()))",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

type HeldExport = tokio::task::JoinHandle<Result<PersonExport, GdprError>>;

/// Taken by the tests that keep an export running: the export slots (two per process) are
/// shared by this whole binary, so they would otherwise wait for each other's slots.
static HOLDS_AN_EXPORT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Starts an export of the fixture's target by its current manager and answers once it is in
/// its module step, where it stays until the sender fires.
async fn export_held_in_modules(
    pool: &PgPool,
    fixture: &Fixture,
) -> (tokio::sync::oneshot::Sender<()>, HeldExport) {
    let subject = subject(pool, fixture, Actor::Current, fixture.target).await;
    let (in_modules, reached) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let service = GdprService::new(pool.clone());
    let export = tokio::spawn(async move {
        service
            .export(&subject, |_| async move {
                in_modules.send(()).unwrap();
                released.await.unwrap();
                Ok(Map::new())
            })
            .await
    });
    reached.await.unwrap();
    (release, export)
}

#[tokio::test]
async fn an_export_waits_for_an_erasure_of_a_person_it_shows() {
    with_migrated_pool(|pool| async move {
        let _slots = HOLDS_AN_EXPORT.lock().await;
        let fixture = build_fixture(&pool).await;
        let previous = fixture.person(Actor::Previous).0;
        let current = fixture.person(Actor::Current).0;
        // The person, and a previous manager: their erasure removes rows the export shows.
        for (name, erased, eraser) in [
            ("the person", fixture.target.0, current),
            ("a previous manager", previous, previous),
        ] {
            let subject = subject(&pool, &fixture, Actor::Current, fixture.target).await;
            let erasure = begin_person_erasure(&pool, erased, Eraser::Manager(eraser))
                .await
                .unwrap();
            let service = GdprService::new(pool.clone());
            let export = tokio::spawn(async move { service.export(&subject, no_modules).await });
            while !someone_waits_on_the_lock(&pool).await {
                assert!(
                    !export.is_finished(),
                    "{name}: the export ran while their erasure held its lock"
                );
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert!(
                audit(&pool).await.is_empty(),
                "{name}: nothing exported yet"
            );
            drop(erasure);
            let exported = export.await.unwrap();
            assert!(
                exported.is_ok(),
                "{name}: the export runs once the erasure ends"
            );
            sqlx::query("delete from core.audit_log")
                .execute(&pool)
                .await
                .unwrap();
        }
    })
    .await;
}

#[tokio::test]
async fn an_erasure_of_the_person_waits_for_an_export_in_progress() {
    with_migrated_pool(|pool| async move {
        let _slots = HOLDS_AN_EXPORT.lock().await;
        let fixture = build_fixture(&pool).await;
        let (release, export) = export_held_in_modules(&pool, &fixture).await;
        let (target, current) = (fixture.target.0, fixture.person(Actor::Current).0);
        let erase_pool = pool.clone();
        let erasure = tokio::spawn(async move {
            begin_person_erasure(&erase_pool, target, Eraser::Manager(current))
                .await
                .map(drop)
        });
        while !someone_waits_on_the_lock(&pool).await {
            assert!(
                !erasure.is_finished(),
                "the erasure went past its checks while an export of the person ran"
            );
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // Under the 5 s people-lock wait: the waiting erasure holds off no other people write.
        let other = fixture.person(Actor::Other).0;
        let created = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            access::create_managed_person(&pool, other, "Someone", "someone@example.test"),
        )
        .await;
        release.send(()).unwrap();
        assert!(export.await.unwrap().is_ok(), "the export completes");
        assert!(
            erasure.await.unwrap().is_ok(),
            "the erasure goes on once the export ends"
        );
        assert!(
            matches!(created, Ok(Ok(_))),
            "creating someone else does not wait for the waiting erasure"
        );
    })
    .await;
}

#[tokio::test]
async fn an_export_holds_off_no_people_write_about_someone_else() {
    with_migrated_pool(|pool| async move {
        let _slots = HOLDS_AN_EXPORT.lock().await;
        let fixture = build_fixture(&pool).await;
        let (release, export) = export_held_in_modules(&pool, &fixture).await;
        let other = fixture.person(Actor::Other).0;
        // Under the 5 s people-lock wait: a write queued behind the export would run past it.
        let quick = std::time::Duration::from_secs(2);
        let created = tokio::time::timeout(
            quick,
            access::create_managed_person(&pool, other, "Someone", "someone@example.test"),
        )
        .await;
        let (_, newcomer) = tokio::time::timeout(quick, sign_in(&pool, "newcomer"))
            .await
            .expect("a first sign-in does not wait for the export");
        let newcomer = newcomer.person.unwrap();
        let erased = tokio::time::timeout(
            quick,
            begin_person_erasure(&pool, newcomer, Eraser::Manager(newcomer)),
        )
        .await;
        release.send(()).unwrap();
        assert!(export.await.unwrap().is_ok(), "the export completes");
        assert!(
            matches!(created, Ok(Ok(_))),
            "creating someone else does not wait for the export"
        );
        assert!(
            matches!(erased, Ok(Ok(_))),
            "erasing someone the export does not show does not wait for it"
        );
    })
    .await;
}

#[tokio::test]
async fn exports_run_side_by_side() {
    with_migrated_pool(|pool| async move {
        let _slots = HOLDS_AN_EXPORT.lock().await;
        let fixture = build_fixture(&pool).await;
        let first = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let second = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let (in_modules, reached) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let service = GdprService::new(pool.clone());
        let held = service.clone();
        let export = tokio::spawn(async move {
            held.export(&first, |_| async move {
                in_modules.send(()).unwrap();
                released.await.unwrap();
                Ok(Map::new())
            })
            .await
        });
        reached.await.unwrap();
        let other = tokio::time::timeout(
            // Under the 5 s lock wait an exclusive hold would run into; leaves room for
            // the other tests of this binary, which share the export slots.
            std::time::Duration::from_secs(4),
            service.export(&second, no_modules),
        )
        .await;
        release.send(()).unwrap();
        assert!(export.await.unwrap().is_ok(), "the first export completes");
        assert!(
            matches!(other, Ok(Ok(_))),
            "a second export does not wait for the first"
        );
    })
    .await;
}

#[tokio::test]
async fn a_hung_module_export_times_out_without_an_audit_entry() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let subject = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let service = GdprService::new(pool.clone())
            .with_module_erase_timeout(std::time::Duration::from_millis(200));
        let exported = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            service.export(&subject, |_| std::future::pending()),
        )
        .await
        .expect("the export's module step is bounded");
        assert!(
            matches!(exported, Err(GdprError::ModuleExportTimeout)),
            "the module step's timeout comes out: {exported:?}"
        );
        assert!(audit(&pool).await.is_empty(), "no audit entry");
    })
    .await;
}
