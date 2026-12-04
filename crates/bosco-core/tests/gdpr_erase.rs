//! GDPR erasure and retention through `bosco-core` (core-only: module crates cannot erase),
//! against the compose Postgres: one passing and one failing case per refusal (port of
//! `apps/api/test/gdpr/`).
// Helpers outside #[test] fns abort the test on a failed step too.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

// bosco-contract's support module (it also serves the rights matrix).
#[path = "../../bosco-contract/tests/common/mod.rs"]
mod common;

use bosco_contract::{
    ErasureStep, GdprCall, GdprError, GdprService, GdprSubject, ManagerContext, PersonId,
    RightsService,
};
use bosco_core::{RetentionFailed, RetentionService, RetentionSettings, erase_person};
use common::fixture::{Actor, Fixture, build_fixture, hand_over};
use common::with_migrated_pool;
use serde_json::{Map, Value};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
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

async fn no_module_erase(_: ErasureStep) -> Result<(), GdprError> {
    Ok(())
}

async fn person_exists(pool: &PgPool, person: PersonId) -> bool {
    sqlx::query_scalar::<_, bool>("select exists (select 1 from core.person where id = $1)")
        .bind(person.0)
        .fetch_one(pool)
        .await
        .unwrap()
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

async fn purposes(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "select purpose from core.audit_log where action = 'purge' order by occurred_at, id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_proof_gone_stale_by_a_handover_erases_nothing() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let service = GdprService::new(pool.clone());
        let rights = RightsService::new(pool.clone(), false);
        let erase_proof = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let current = fixture.person(Actor::Current).0;
        hand_over(&pool, fixture.target.0, current, "other@example.test").await;
        let erased = erase_person(&service, &rights, erase_proof, no_module_erase).await;
        assert!(matches!(erased, Err(GdprError::NotManaged)), "erase: 404");
        assert!(person_exists(&pool, fixture.target).await, "nothing erased");
        assert!(audit(&pool).await.is_empty(), "no audit entry");
    })
    .await;
}

#[tokio::test]
async fn the_current_manager_erases_the_person_with_an_erase_entry() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let subject = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let current = fixture.person(Actor::Current);
        let service = GdprService::new(pool.clone());
        let rights = RightsService::new(pool.clone(), false);
        let mut called = None;
        erase_person(&service, &rights, subject, |step| {
            called = Some(step.call());
            no_module_erase(step)
        })
        .await
        .unwrap();
        let expected = GdprCall {
            actor: Some(current),
            person: fixture.target,
        };
        assert_eq!(
            called,
            Some(expected),
            "the module step ran first, for the person"
        );
        assert!(
            !person_exists(&pool, fixture.target).await,
            "the person is gone"
        );
        assert_eq!(
            audit(&pool).await,
            [("erase".to_owned(), Some(current.0), Some(fixture.target.0))],
            "one erase entry"
        );
    })
    .await;
}

#[tokio::test]
async fn still_manages_refuses_until_the_reports_are_gone() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let service = GdprService::new(pool.clone());
        let rights = RightsService::new(pool.clone(), false);
        let current = fixture.person(Actor::Current);
        // nPlus2 manages current, who manages the target.
        let refused = erase_person(
            &service,
            &rights,
            subject(&pool, &fixture, Actor::NPlus2, current).await,
            no_module_erase,
        )
        .await;
        assert!(
            matches!(refused, Err(GdprError::StillManages)),
            "409 still_manages"
        );
        assert!(person_exists(&pool, current).await, "nothing erased");
        let target = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        erase_person(&service, &rights, target, no_module_erase)
            .await
            .unwrap();
        let subject = subject(&pool, &fixture, Actor::NPlus2, current).await;
        erase_person(&service, &rights, subject, no_module_erase)
            .await
            .unwrap();
        assert!(
            !person_exists(&pool, current).await,
            "erased once they manage no one"
        );
    })
    .await;
}

#[tokio::test]
async fn the_local_manager_cannot_be_erased_in_local_mode_only() {
    with_migrated_pool(|pool| async move {
        let service = GdprService::new(pool.clone());
        let rights = RightsService::new(pool.clone(), false);
        let local = bosco_core::local_rights(pool.clone(), false);
        let me = local.local_manager().await.unwrap();
        // The local manager still erases the people they manage.
        let report = bosco_db::access::create_managed_person(
            &pool,
            me.person_id().0,
            "Report",
            "report@example.test",
        )
        .await
        .unwrap();
        let report = GdprSubject::resolve(&local, &me, PersonId(report.id))
            .await
            .unwrap();
        erase_person(&service, &local, report, no_module_erase)
            .await
            .unwrap();
        let refused = erase_person(
            &service,
            &local,
            GdprSubject::Myself(me.clone()),
            no_module_erase,
        )
        .await;
        assert!(
            matches!(refused, Err(GdprError::LocalSelfErasure)),
            "409 local_self_erasure"
        );
        assert!(person_exists(&pool, me.person_id()).await, "nothing erased");
        // Google mode: no local manager, a manager erases themselves.
        erase_person(
            &service,
            &rights,
            GdprSubject::Myself(me.clone()),
            no_module_erase,
        )
        .await
        .unwrap();
        assert!(
            !person_exists(&pool, me.person_id()).await,
            "self-erasure in Google mode"
        );
    })
    .await;
}

#[tokio::test]
async fn local_mode_refuses_every_erasure_when_its_manager_cannot_be_read() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        // Another subject holds the local manager's email: the local account upsert conflicts.
        let conflicting = bosco_db::accounts::OidcIdentity {
            subject: "not-local".to_owned(),
            ..bosco_contract::local_manager_identity()
        };
        bosco_db::accounts::upsert_account_from_oidc(&pool, &conflicting)
            .await
            .unwrap();
        let local = bosco_core::local_rights(pool.clone(), false);
        let proof = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let refused = erase_person(
            &GdprService::new(pool.clone()),
            &local,
            proof,
            no_module_erase,
        )
        .await;
        assert!(
            matches!(refused, Err(GdprError::LocalSelfErasure)),
            "the guard fails closed: 409 local_self_erasure"
        );
        assert!(person_exists(&pool, fixture.target).await, "nothing erased");
    })
    .await;
}

#[tokio::test]
async fn a_module_failure_keeps_the_core_and_a_retry_erases() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let service = GdprService::new(pool.clone());
        let rights = RightsService::new(pool.clone(), false);
        let first = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let failed = erase_person(&service, &rights, first, |_| async {
            Err(GdprError::ErasureIncomplete)
        })
        .await;
        assert!(
            matches!(failed, Err(GdprError::ErasureIncomplete)),
            "503 erasure_incomplete"
        );
        assert!(
            person_exists(&pool, fixture.target).await,
            "the core rolled back"
        );
        assert!(audit(&pool).await.is_empty(), "no erase entry");
        let retry = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        erase_person(&service, &rights, retry, no_module_erase)
            .await
            .unwrap();
        assert!(
            !person_exists(&pool, fixture.target).await,
            "the retry erases"
        );
    })
    .await;
}

#[tokio::test]
async fn a_module_step_past_the_timeout_keeps_the_core_and_releases_the_lock() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let rights = RightsService::new(pool.clone(), false);
        let service = GdprService::new(pool.clone())
            .with_module_erase_timeout(std::time::Duration::from_millis(50));
        let first = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        let timed_out = erase_person(&service, &rights, first, |_| async {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            Ok(())
        })
        .await;
        assert!(
            matches!(timed_out, Err(GdprError::ErasureIncomplete)),
            "a hung module step is 503 erasure_incomplete"
        );
        assert!(
            person_exists(&pool, fixture.target).await,
            "the core rolled back"
        );
        assert!(audit(&pool).await.is_empty(), "no erase entry");
        let retry = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        erase_person(&service, &rights, retry, no_module_erase)
            .await
            .unwrap();
        assert!(
            !person_exists(&pool, fixture.target).await,
            "the lock is released: the retry erases"
        );
    })
    .await;
}

#[tokio::test]
async fn note_owners_refuses_a_subject_with_no_manager() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let service = GdprService::new(pool.clone());
        let rights = RightsService::new(pool.clone(), false);
        let current = fixture.person(Actor::Current);
        let target = fixture.target;
        // nPlus2 has no manager.
        let unmanaged = fixture.person(Actor::NPlus2);
        let previous = fixture.person(Actor::Previous);
        let proof = subject(&pool, &fixture, Actor::Previous, previous).await;
        let erased = erase_person(&service, &rights, proof, |step| async move {
            let owners = step.note_owners(&[target, target]).await?;
            assert_eq!(owners.len(), 1, "one owner per subject");
            assert_eq!(owners.get(&target), Some(&current), "the current manager");
            step.note_owners(&[target, unmanaged]).await.map(drop)
        })
        .await;
        assert!(
            matches!(erased, Err(GdprError::SubjectUnmanaged)),
            "409 notes_subject_unmanaged, before the core"
        );
        assert!(person_exists(&pool, previous).await, "nothing erased");
    })
    .await;
}

/// A person who left their manager now: no account, no current attachment.
async fn departed_person(pool: &PgPool, fixture: &Fixture) -> PersonId {
    let current = fixture.person(Actor::Current).0;
    let person =
        bosco_db::access::create_managed_person(pool, current, "Gone", "gone@example.test")
            .await
            .unwrap();
    sqlx::query("update core.manager_attachment set ended_at = now() where person_id = $1")
        .bind(person.id)
        .execute(pool)
        .await
        .unwrap();
    PersonId(person.id)
}

#[tokio::test]
async fn retention_erases_the_departed_and_old_audit_entries() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let departed = departed_person(&pool, &fixture).await;
        let subject = subject(&pool, &fixture, Actor::Current, fixture.target).await;
        GdprService::new(pool.clone())
            .export(&subject, no_modules)
            .await
            .unwrap();
        let settings = RetentionSettings {
            audit_log_days: Some(30),
            departed_people_days: Some(30),
        };
        let later = OffsetDateTime::now_utc() + Duration::days(60);
        let mut erased_by_modules = Vec::new();
        RetentionService::new(pool.clone())
            .purge(later, settings, |step| {
                erased_by_modules.push(step.call());
                no_module_erase(step)
            })
            .await
            .unwrap();
        let expected = GdprCall {
            actor: None,
            person: departed,
        };
        // The fixture's unlinked account left its person behind, with no attachment: departed.
        assert_eq!(
            erased_by_modules.len(),
            2,
            "both departed: {erased_by_modules:?}"
        );
        assert!(
            erased_by_modules.contains(&expected),
            "modules erase the departed, no actor"
        );
        assert!(
            !person_exists(&pool, departed).await,
            "the departed person is erased"
        );
        assert!(
            person_exists(&pool, fixture.target).await,
            "a managed person stays"
        );
        assert_eq!(
            purposes(&pool).await,
            ["audit-log deleted=1", "departed-people erased=2"],
            "one purge entry per category, counts only"
        );
        // Idempotent: nothing more to delete.
        RetentionService::new(pool.clone())
            .purge(later, settings, no_module_erase)
            .await
            .unwrap();
        // The first run's four entries (two purge, two erase) are past the date too.
        assert_eq!(
            purposes(&pool).await,
            ["audit-log deleted=4", "departed-people erased=0"],
            "second run"
        );
    })
    .await;
}

#[tokio::test]
async fn retention_fails_the_run_when_a_departed_erasure_fails() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        let departed = departed_person(&pool, &fixture).await;
        let settings = RetentionSettings {
            audit_log_days: None,
            departed_people_days: Some(30),
        };
        let later = OffsetDateTime::now_utc() + Duration::days(60);
        let failed = RetentionService::new(pool.clone())
            .purge(later, settings, |_| async {
                Err(GdprError::ErasureIncomplete)
            })
            .await;
        assert_eq!(failed, Err(RetentionFailed), "the run fails");
        assert!(person_exists(&pool, departed).await, "the person stays");
        assert_eq!(
            purposes(&pool).await,
            ["departed-people erased=0 erasure_incomplete=2"],
            "skipped, counted by code"
        );
        // Off categories write nothing.
        RetentionService::new(pool.clone())
            .purge(later, RetentionSettings::default(), no_module_erase)
            .await
            .unwrap();
        assert_eq!(
            purposes(&pool).await.len(),
            1,
            "no entry for categories that are off"
        );
    })
    .await;
}

#[tokio::test]
async fn retention_skips_a_person_attached_again_and_a_day_count_out_of_range() {
    with_migrated_pool(|pool| async move {
        let fixture = build_fixture(&pool).await;
        departed_person(&pool, &fixture).await;
        let current = fixture.person(Actor::Current).0;
        let settings = RetentionSettings {
            audit_log_days: Some(u32::MAX),
            departed_people_days: Some(30),
        };
        let later = OffsetDateTime::now_utc() + Duration::days(60);
        // The first erasure attaches the other departed person again: listed, then refused.
        let mut first = true;
        RetentionService::new(pool.clone())
            .purge(later, settings, |step| {
                let attach = std::mem::take(&mut first);
                let pool = pool.clone();
                async move {
                    if attach {
                        sqlx::query(
                            "insert into core.manager_attachment (person_id, manager_id)
                             select p.id, $1 from core.person p
                             where p.id <> $2
                               and not exists (select 1 from core.account a
                                               where a.person_id = p.id)
                               and not exists (select 1 from core.manager_attachment m
                                               where m.person_id = p.id and m.ended_at is null)",
                        )
                        .bind(current)
                        .bind(step.call().person.0)
                        .execute(&pool)
                        .await
                        .unwrap();
                    }
                    Ok(())
                }
            })
            .await
            .unwrap();
        assert_eq!(
            purposes(&pool).await,
            [
                "audit-log deleted=0",
                "departed-people erased=1 not_departed=1"
            ],
            "nothing is u32::MAX days old; not_departed is an expected skip"
        );
    })
    .await;
}
