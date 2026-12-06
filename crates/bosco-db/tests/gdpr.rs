//! GDPR export, erasure and retention purge at the database level. `packages/db` has no suite
//! of its own for them: these port the database-side cases of `apps/api/test/gdpr/`
//! (person-export, person-erase, retention), which reach the queries through HTTP.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::future::Future;

use bosco_db::access::{Handover, create_managed_person, hand_over_person};
use bosco_db::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_db::audit_log::{AuditAction, AuditEntry, append_audit_entry};
use bosco_db::jobs::{JobKind, NewJob, enqueue};
use bosco_db::people_lock::PeopleLockError;
use bosco_db::person_erase::{
    Eraser, ErasureError, ErasureRefusal, begin_person_erasure, find_departed_people,
};
use bosco_db::person_export::read_person_core_export;
use bosco_db::sessions::create_session;
use bosco_db::teams::{Membership, add_team_member, create_owned_team};
use common::with_migrated_pool;
use serde_json::json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

// Fictitious records on the reserved example.com domain (RFC 2606).
async fn sign_in(pool: &PgPool, name: &str) -> (Uuid, Uuid) {
    let account = upsert_account_from_oidc(
        pool,
        &OidcIdentity {
            subject: format!("sub-{name}"),
            email: format!("{name}@example.com"),
            display_name: name.to_owned(),
        },
    )
    .await
    .unwrap();
    (
        account.person_id.expect("sign-in linked no person"),
        account.id,
    )
}

fn entry(actor: Option<Uuid>, subject: Option<Uuid>) -> AuditEntry {
    AuditEntry {
        actor_person_id: actor,
        action: AuditAction::Decrypt,
        subject_person_id: subject,
        module: None,
        purpose: None,
    }
}

struct Fixture {
    pool: PgPool,
    previous: Uuid,
    current: Uuid,
    current_account: Uuid,
    n_plus_2: Uuid,
    other: Uuid,
    target: Uuid,
}

/// The API suites' fixture: Target managed by Previous, then handed over to Current; Current
/// managed by N+2; Other unrelated.
async fn with_fixture<F, Fut>(body: F)
where
    F: FnOnce(Fixture) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    with_migrated_pool(|pool, _| async move {
        let (previous, _) = sign_in(&pool, "previous").await;
        let (current, current_account) = sign_in(&pool, "current").await;
        let (n_plus_2, _) = sign_in(&pool, "nplus2").await;
        let (other, _) = sign_in(&pool, "other").await;
        let target = create_managed_person(&pool, previous, "Target", "target@example.com")
            .await
            .unwrap()
            .id;
        let mut tx = pool.begin().await.unwrap();
        hand_over_person(
            &mut tx,
            &Handover {
                person_id: target,
                from_manager_id: previous,
                to_manager_email: "current@example.com".to_owned(),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        sqlx::query("insert into core.manager_attachment (person_id, manager_id) values ($1, $2)")
            .bind(current)
            .bind(n_plus_2)
            .execute(&pool)
            .await
            .unwrap();
        body(Fixture {
            pool,
            previous,
            current,
            current_account,
            n_plus_2,
            other,
            target,
        })
        .await;
    })
    .await;
}

async fn count(pool: &PgPool, sql: &'static str, id: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

// --- export ---

#[tokio::test]
async fn export_is_none_for_a_person_who_does_not_exist_or_is_not_managed() {
    with_fixture(|f| async move {
        let missing = Uuid::nil();
        assert_eq!(
            read_person_core_export(&f.pool, f.current, missing)
                .await
                .unwrap(),
            None
        );
        // The previous manager and an unrelated one read nothing; nor does the N+2.
        for manager in [f.previous, f.other, f.n_plus_2] {
            let export = read_person_core_export(&f.pool, manager, f.target)
                .await
                .unwrap();
            assert_eq!(export, None, "manager {manager}");
        }
    })
    .await;
}

#[tokio::test]
async fn export_holds_the_core_rows_about_the_person() {
    with_fixture(|f| async move {
        let team = create_owned_team(&f.pool, f.current, "Platform")
            .await
            .unwrap();
        let foreign = create_owned_team(&f.pool, f.other, "Foreign")
            .await
            .unwrap();
        let membership = |manager_id, team_id| Membership {
            manager_id,
            team_id,
            person_id: f.target,
        };
        add_team_member(&f.pool, membership(f.current, team.id))
            .await
            .unwrap();
        // Another manager's team (inserted directly: Other may not add Target).
        sqlx::query("insert into core.team_membership (team_id, person_id) values ($1, $2)")
            .bind(foreign.id)
            .bind(f.target)
            .execute(&f.pool)
            .await
            .unwrap();
        append_audit_entry(&f.pool, &entry(Some(f.current), Some(f.target)))
            .await
            .unwrap();
        append_audit_entry(&f.pool, &entry(Some(f.other), None))
            .await
            .unwrap();
        // The person's own activity as a manager stays theirs: only their own export shows it.
        append_audit_entry(&f.pool, &entry(Some(f.target), None))
            .await
            .unwrap();

        let export = read_person_core_export(&f.pool, f.current, f.target)
            .await
            .unwrap()
            .expect("the current manager exports Target");
        assert_eq!(export.person.id, f.target);
        assert_eq!(export.person.display_name, "Target");
        assert_eq!(export.person.email, "target@example.com");
        assert_eq!(export.account, None);
        let attachments: Vec<_> = export
            .manager_attachments
            .iter()
            .map(|a| (a.manager_id, a.ended_at.is_some()))
            .collect();
        assert_eq!(attachments, [(f.previous, true), (f.current, false)]);
        let memberships: Vec<_> = export
            .team_memberships
            .iter()
            .map(|m| (m.team_id, m.team_name.as_deref(), m.ended_at))
            .collect();
        assert_eq!(
            memberships,
            [(team.id, Some("Platform"), None), (foreign.id, None, None)]
        );
        assert!(export.owned_teams.is_empty());
        let audit: Vec<_> = export
            .audit_entries
            .iter()
            .map(|e| (e.action.as_str(), e.actor_person_id, e.subject_person_id))
            .collect();
        assert_eq!(audit, [("decrypt", Some(f.current), Some(f.target))]);
    })
    .await;
}

#[tokio::test]
async fn a_manager_exports_themselves_with_account_teams_and_own_activity() {
    with_fixture(|f| async move {
        let team = create_owned_team(&f.pool, f.current, "Platform")
            .await
            .unwrap();
        let mut own = entry(Some(f.current), None);
        own.module = Some("fixture".to_owned());
        append_audit_entry(&f.pool, &own).await.unwrap();
        create_session(&f.pool, f.current_account, 3600)
            .await
            .unwrap();

        let export = read_person_core_export(&f.pool, f.current, f.current)
            .await
            .unwrap()
            .expect("a manager exports themselves");
        let account = export.account.expect("the account is linked");
        assert_eq!(account.id, f.current_account);
        assert_eq!(account.email, "current@example.com");
        assert_eq!(account.display_name, "current");
        let managers: Vec<_> = export
            .manager_attachments
            .iter()
            .map(|a| a.manager_id)
            .collect();
        assert_eq!(managers, [f.n_plus_2]);
        let owned: Vec<_> = export
            .owned_teams
            .iter()
            .map(|t| (t.id, t.name.as_str()))
            .collect();
        assert_eq!(owned, [(team.id, "Platform")]);
        let audit: Vec<_> = export
            .audit_entries
            .iter()
            .map(|e| (e.actor_person_id, e.module.as_deref()))
            .collect();
        assert_eq!(audit, [(Some(f.current), Some("fixture"))]);
    })
    .await;
}

// --- erase ---

#[tokio::test]
async fn erasure_is_refused_to_a_manager_who_does_not_manage_the_person() {
    with_fixture(|f| async move {
        // Other erasing Current, who manages Target: not their report, checked first.
        let rows = [
            (f.other, f.target),
            (f.previous, f.target),
            (f.current, Uuid::nil()),
            (f.other, f.current),
        ];
        for (manager, person) in rows {
            let refused = begin_person_erasure(&f.pool, person, Eraser::Manager(manager)).await;
            assert!(
                matches!(
                    refused,
                    Err(ErasureError::Refused(ErasureRefusal::NotManaged))
                ),
                "{manager} erasing {person}: {:?}",
                refused.err()
            );
        }
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                f.target
            )
            .await,
            1
        );
    })
    .await;
}

#[tokio::test]
async fn erasure_is_refused_while_the_person_manages_someone() {
    with_fixture(|f| async move {
        // Current manages Target: neither they nor their N+2 may erase them yet.
        for manager in [f.current, f.n_plus_2] {
            let refused = begin_person_erasure(&f.pool, f.current, Eraser::Manager(manager)).await;
            assert!(
                matches!(
                    refused,
                    Err(ErasureError::Refused(ErasureRefusal::StillManages))
                ),
                "{manager}: {:?}",
                refused.err()
            );
        }
        assert_eq!(ErasureRefusal::StillManages.code(), "still_manages");
        assert_eq!(ErasureRefusal::NotManaged.code(), "not_managed");
        assert_eq!(ErasureRefusal::NotDeparted.code(), "not_departed");
    })
    .await;
}

#[tokio::test]
async fn erasure_deletes_every_core_row_naming_the_person_and_keeps_the_audit() {
    with_fixture(|f| async move {
        // Target becomes a manager of their own, then hands their report back; they own a team.
        let report = create_managed_person(&f.pool, f.target, "Report", "report@example.com")
            .await
            .unwrap()
            .id;
        let owned = create_owned_team(&f.pool, f.target, "Owned").await.unwrap();
        sqlx::query("insert into core.team_membership (team_id, person_id) values ($1, $2)")
            .bind(owned.id)
            .bind(report)
            .execute(&f.pool)
            .await
            .unwrap();
        sqlx::query("update core.manager_attachment set ended_at = now() where manager_id = $1")
            .bind(f.target)
            .execute(&f.pool)
            .await
            .unwrap();
        let team = create_owned_team(&f.pool, f.current, "Platform")
            .await
            .unwrap();
        add_team_member(
            &f.pool,
            Membership {
                manager_id: f.current,
                team_id: team.id,
                person_id: f.target,
            },
        )
        .await
        .unwrap();
        sqlx::query(
            "insert into core.manager_key (manager_person_id, wrapped_key) values ($1, $2)",
        )
        .bind(f.target)
        .bind(vec![1_u8, 2, 3])
        .execute(&f.pool)
        .await
        .unwrap();
        append_audit_entry(&f.pool, &entry(Some(f.current), Some(f.target)))
            .await
            .unwrap();

        let checked = begin_person_erasure(&f.pool, f.target, Eraser::Manager(f.current))
            .await
            .unwrap();
        checked.erase_core().await.unwrap().commit().await.unwrap();

        let id = f.target;
        let queries = [
            "select count(*) from core.person where id = $1",
            "select count(*) from core.manager_attachment where person_id = $1 or manager_id = $1",
            "select count(*) from core.team_membership where person_id = $1",
            "select count(*) from core.team where manager_person_id = $1",
            "select count(*) from core.manager_key where manager_person_id = $1",
        ];
        for sql in queries {
            assert_eq!(count(&f.pool, sql, id).await, 0, "{sql}");
        }
        // The owned team went with every membership in it; the report stays.
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.team_membership where team_id = $1",
                owned.id
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                report
            )
            .await,
            1
        );
        let audit: Vec<(String, Option<Uuid>)> = sqlx::query_as(
            "select action, actor_person_id from core.audit_log where subject_person_id = $1
             order by occurred_at, id",
        )
        .bind(id)
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(
            audit,
            [
                ("decrypt".to_owned(), Some(f.current)),
                ("erase".to_owned(), Some(f.current))
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_manager_erases_themselves_with_their_account_and_sessions() {
    with_fixture(|f| async move {
        let (alone, account) = sign_in(&f.pool, "alone").await;
        create_session(&f.pool, account, 3600).await.unwrap();
        let checked = begin_person_erasure(&f.pool, alone, Eraser::Manager(alone))
            .await
            .unwrap();
        checked.erase_core().await.unwrap().commit().await.unwrap();
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.account where id = $1",
                account
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.session where account_id = $1",
                account
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                alone
            )
            .await,
            0
        );
    })
    .await;
}

#[tokio::test]
async fn a_failed_module_step_rolls_the_core_back_and_releases_the_lock() {
    with_fixture(|f| async move {
        let checked = begin_person_erasure(&f.pool, f.target, Eraser::Manager(f.current))
            .await
            .unwrap();
        // A module erasure failed: the caller drops the erasure instead of erasing the core.
        drop(checked);
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                f.target
            )
            .await,
            1
        );
        // The retry completes: the people lock went with the rolled-back transaction.
        let retry = begin_person_erasure(&f.pool, f.target, Eraser::Manager(f.current))
            .await
            .unwrap();
        retry.erase_core().await.unwrap().commit().await.unwrap();
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                f.target
            )
            .await,
            0
        );
    })
    .await;
}

// --- retention purge ---

/// A person created `days` ago whose only manager attachment ended `days` ago.
async fn departed_person(f: &Fixture, name: &str, days: i64) -> Uuid {
    let id = create_managed_person(&f.pool, f.current, name, &format!("{name}@example.com"))
        .await
        .unwrap()
        .id;
    let then = OffsetDateTime::now_utc() - Duration::days(days);
    sqlx::query("update core.person set created_at = $2 where id = $1")
        .bind(id)
        .bind(then)
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query(
        "update core.manager_attachment set started_at = $2 - interval '1 day', ended_at = $2
         where person_id = $1",
    )
    .bind(id)
    .bind(then)
    .execute(&f.pool)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn the_purge_lists_and_erases_only_people_departed_before_the_date() {
    with_fixture(|f| async move {
        let departed = departed_person(&f, "departed", 31).await;
        let recent = departed_person(&f, "recent", 29).await;
        let cutoff = OffsetDateTime::now_utc() - Duration::days(30);
        // Managed now (Target) or holding an account (the managers): never listed.
        assert_eq!(
            find_departed_people(&f.pool, cutoff).await.unwrap(),
            [departed]
        );

        let refused = begin_person_erasure(
            &f.pool,
            recent,
            Eraser::RetentionPurge {
                departed_before: cutoff,
            },
        )
        .await;
        assert!(
            matches!(
                refused,
                Err(ErasureError::Refused(ErasureRefusal::NotDeparted))
            ),
            "{:?}",
            refused.err()
        );
        let checked = begin_person_erasure(
            &f.pool,
            departed,
            Eraser::RetentionPurge {
                departed_before: cutoff,
            },
        )
        .await
        .unwrap();
        checked.erase_core().await.unwrap().commit().await.unwrap();
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                departed
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &f.pool,
                "select count(*) from core.person where id = $1",
                recent
            )
            .await,
            1
        );
        let erase: Vec<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "select actor_person_id, subject_person_id from core.audit_log where action = 'erase'",
        )
        .fetch_all(&f.pool)
        .await
        .unwrap();
        assert_eq!(erase, [(None, Some(departed))]);
    })
    .await;
}

#[tokio::test]
async fn the_purge_never_lists_a_person_who_manages_someone_or_owns_a_team() {
    with_fixture(|f| async move {
        let manager = departed_person(&f, "manager", 60).await;
        let report = departed_person(&f, "report", 60).await;
        let owner = departed_person(&f, "owner", 60).await;
        // No account, no manager of their own, but a current report: a manager, kept.
        sqlx::query("insert into core.manager_attachment (person_id, manager_id) values ($1, $2)")
            .bind(report)
            .bind(manager)
            .execute(&f.pool)
            .await
            .unwrap();
        create_owned_team(&f.pool, owner, "Kept").await.unwrap();
        let cutoff = OffsetDateTime::now_utc() - Duration::days(30);
        assert_eq!(
            find_departed_people(&f.pool, cutoff).await.unwrap(),
            Vec::<Uuid>::new()
        );
        for person in [manager, report, owner] {
            let refused = begin_person_erasure(
                &f.pool,
                person,
                Eraser::RetentionPurge {
                    departed_before: cutoff,
                },
            )
            .await;
            assert!(
                matches!(
                    refused,
                    Err(ErasureError::Refused(ErasureRefusal::NotDeparted))
                ),
                "{person}: {:?}",
                refused.err()
            );
        }
    })
    .await;
}

#[tokio::test]
async fn erasure_gives_up_within_the_bound_while_another_people_write_holds_the_lock() {
    with_fixture(|f| async move {
        let holder = begin_person_erasure(&f.pool, f.target, Eraser::Manager(f.current))
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let busy = begin_person_erasure(&f.pool, f.target, Eraser::Manager(f.current)).await;
        assert!(
            matches!(busy, Err(ErasureError::PeopleLock(PeopleLockError::Busy))),
            "{:?}",
            busy.err()
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        drop(holder);
    })
    .await;
}

// --- job queue ---

async fn queue_job(pool: &PgPool, manager: Option<Uuid>, data: serde_json::Value) -> Uuid {
    let job = NewJob {
        queue: "bosco-module.fixture",
        kind: JobKind::Event,
        name: "person.handed-over",
        manager_id: manager,
        data: &data,
        max_attempts: 4,
        delay: std::time::Duration::ZERO,
    };
    let mut conn = pool.acquire().await.unwrap();
    enqueue(&mut conn, &job).await.unwrap()
}

async fn finish_job(pool: &PgPool, id: Uuid, state: &'static str) {
    sqlx::query("update bosco_jobs.job set state = $2, finished_at = now() where id = $1")
        .bind(id)
        .bind(state)
        .execute(pool)
        .await
        .unwrap();
}

async fn job_exists(pool: &PgPool, id: Uuid) -> bool {
    let sql = "select count(*) from bosco_jobs.job where id = $1";
    count(pool, sql, id).await == 1
}

#[tokio::test]
async fn erasing_a_person_deletes_the_jobs_naming_them_and_only_those() {
    with_fixture(|f| async move {
        let target = f.target.to_string();
        let pending = queue_job(&f.pool, Some(f.current), json!({ "personId": target })).await;
        let nested = queue_job(
            &f.pool,
            None,
            json!({ "payload": { "people": [{ "ref": target }] } }),
        )
        .await;
        let finished = queue_job(&f.pool, Some(f.current), json!({ "subject": target })).await;
        finish_job(&f.pool, finished, "done").await;
        // A module may write the id in uppercase.
        let uppercase = queue_job(
            &f.pool,
            Some(f.current),
            json!({ "personId": target.to_uppercase() }),
        )
        .await;
        let other_person = queue_job(
            &f.pool,
            Some(f.current),
            json!({ "personId": f.other.to_string() }),
        )
        .await;
        let failed = queue_job(&f.pool, Some(f.current), json!({ "n": 1 })).await;
        sqlx::query("update bosco_jobs.job set last_error = $2 where id = $1")
            .bind(failed)
            .bind(format!("Error: person {target} not found"))
            .execute(&f.pool)
            .await
            .unwrap();
        let no_person = queue_job(&f.pool, Some(f.current), json!({ "n": 1 })).await;
        // The id as a key or inside a longer string is not the person.
        let lookalike = queue_job(
            &f.pool,
            Some(f.current),
            json!({ target.clone(): 1, "note": format!("{target}-x") }),
        )
        .await;

        let checked = begin_person_erasure(&f.pool, f.target, Eraser::Manager(f.current))
            .await
            .unwrap();
        checked.erase_core().await.unwrap().commit().await.unwrap();

        for id in [pending, nested, finished, failed, uppercase] {
            assert!(!job_exists(&f.pool, id).await, "{id}");
        }
        for id in [other_person, no_person, lookalike] {
            assert!(job_exists(&f.pool, id).await, "{id}");
        }
    })
    .await;
}

#[tokio::test]
async fn erasing_a_manager_deletes_the_jobs_queued_for_them() {
    with_fixture(|f| async move {
        let queued = queue_job(&f.pool, Some(f.other), json!({})).await;
        let finished = queue_job(&f.pool, Some(f.other), json!({})).await;
        finish_job(&f.pool, finished, "failed").await;
        let someone_elses = queue_job(&f.pool, Some(f.current), json!({})).await;

        let checked = begin_person_erasure(&f.pool, f.other, Eraser::Manager(f.other))
            .await
            .unwrap();
        checked.erase_core().await.unwrap().commit().await.unwrap();

        for id in [queued, finished] {
            assert!(!job_exists(&f.pool, id).await, "{id}");
        }
        assert!(job_exists(&f.pool, someone_elses).await);
    })
    .await;
}

/// A worker holding a job row (a claim, `complete` or `fail` in flight) cannot stall the
/// erasure, which holds the people lock: its delete gives up within the bound.
#[tokio::test]
async fn erasure_gives_up_within_the_bound_while_a_job_row_is_locked() {
    with_fixture(|f| async move {
        let job = queue_job(&f.pool, Some(f.other), json!({})).await;
        let mut holder = f.pool.begin().await.unwrap();
        sqlx::query("select id from bosco_jobs.job where id = $1 for update")
            .bind(job)
            .execute(&mut *holder)
            .await
            .unwrap();
        let checked = begin_person_erasure(&f.pool, f.other, Eraser::Manager(f.other))
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let busy = tokio::time::timeout(std::time::Duration::from_secs(20), checked.erase_core())
            .await
            .expect("the erasure waited past 20 s on the job row");
        assert!(
            matches!(busy, Err(ErasureError::PeopleLock(PeopleLockError::Busy))),
            "{:?}",
            busy.err()
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        holder.rollback().await.unwrap();
        assert!(job_exists(&f.pool, job).await, "rolled back");
    })
    .await;
}
