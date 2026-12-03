//! People, manager attachments and handovers, case for case with
//! `packages/db/test/access.integration.test.ts`.
// The helpers below are test code too; clippy.toml's in-tests allowance only covers `#[test]`s.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::future::Future;
use std::time::{Duration, Instant};

use bosco_db::access::{
    AccessError, Handover, HandoverRefusal, Person, PersonChanges, PersonHandedOver,
    create_managed_person, current_manager_of, find_managed_person, hand_over_person,
    is_managed_by, is_team_owner, list_managed_persons, managed_since, update_managed_person,
    was_manager_of,
};
use bosco_db::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_db::people_lock::PeopleLockError;
use common::with_migrated_pool;
use sqlx::{Connection, PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

// Fictitious records on the reserved example.com domain (RFC 2606).
/// A manager: a person linked to an account, as after a sign-in.
async fn manager(pool: &PgPool, name: &str) -> Uuid {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.com"),
        display_name: name.to_owned(),
    };
    upsert_account_from_oidc(pool, &identity)
        .await
        .unwrap()
        .person_id
        .expect("sign-in linked no person")
}

async fn create(pool: &PgPool, manager_id: Uuid, name: &str, email: &str) -> Person {
    create_managed_person(pool, manager_id, name, email)
        .await
        .unwrap()
}

async fn attach(pool: &PgPool, person_id: Uuid, manager_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "insert into core.manager_attachment (person_id, manager_id, started_at)
         values ($1, $2, '2025-01-01T00:00:00Z')",
    )
    .bind(person_id)
    .bind(manager_id)
    .execute(pool)
    .await
    .map(|_| ())
}

/// The managers of the person's open attachments.
async fn current_managers(pool: &PgPool, person_id: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar(
        "select manager_id from core.manager_attachment where person_id = $1 and ended_at is null",
    )
    .bind(person_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// `hand_over_person` in its own transaction, committed when it succeeds.
async fn hand_over(
    pool: &PgPool,
    person_id: Uuid,
    from_manager_id: Uuid,
    to_manager_email: &str,
) -> Result<PersonHandedOver, AccessError> {
    let mut tx = pool.begin().await.unwrap();
    let handover = Handover {
        person_id,
        from_manager_id,
        to_manager_email: to_manager_email.to_owned(),
    };
    let handed_over = hand_over_person(&mut tx, &handover).await?;
    tx.commit().await.unwrap();
    Ok(handed_over)
}

fn refusal(result: Result<PersonHandedOver, AccessError>) -> HandoverRefusal {
    match result {
        Err(AccessError::HandoverRefused(reason)) => reason,
        other => panic!("expected a refused handover, got {other:?}"),
    }
}

// list_managed_persons and is_managed_by

#[tokio::test]
async fn shows_a_manager_only_the_people_currently_attached_to_them_not_their_n_plus_2() {
    with_migrated_pool(|pool, _| async move {
        let boss = manager(&pool, "boss").await;
        let lead = manager(&pool, "lead").await;
        let report = create(&pool, lead, "Report", "report@example.com").await;
        let former = create(&pool, boss, "Former", "former@example.com").await;
        attach(&pool, lead, boss).await.unwrap();
        hand_over(&pool, former.id, boss, "lead@example.com")
            .await
            .unwrap();

        let boss_sees = list_managed_persons(&pool, boss).await.unwrap();
        assert_eq!(boss_sees.iter().map(|p| p.id).collect::<Vec<_>>(), [lead]);
        let lead_sees = list_managed_persons(&pool, lead).await.unwrap();
        let names: Vec<_> = lead_sees.iter().map(|p| p.display_name.as_str()).collect();
        assert_eq!(names, ["Former", "Report"]);

        assert!(is_managed_by(&pool, report.id, lead).await.unwrap());
        assert!(!is_managed_by(&pool, report.id, boss).await.unwrap());
        assert!(!is_managed_by(&pool, former.id, boss).await.unwrap());
    })
    .await;
}

// current_manager_of and managed_since (no TS case: used by the API's tests)

#[tokio::test]
async fn names_the_current_manager_and_when_the_attachment_started() {
    with_migrated_pool(|pool, _| async move {
        let lead = manager(&pool, "lead").await;
        let other = manager(&pool, "other").await;
        let report = create(&pool, lead, "Report", "report@example.com").await;

        assert_eq!(
            current_manager_of(&pool, report.id).await.unwrap(),
            Some(lead)
        );
        assert_eq!(current_manager_of(&pool, lead).await.unwrap(), None);
        let since = managed_since(&pool, lead, report.id)
            .await
            .unwrap()
            .unwrap();
        assert!((OffsetDateTime::now_utc() - since).whole_seconds().abs() < 10);
        assert_eq!(managed_since(&pool, other, report.id).await.unwrap(), None);
    })
    .await;
}

// create_managed_person

#[tokio::test]
async fn creates_the_person_attached_to_the_manager() {
    with_migrated_pool(|pool, _| async move {
        let lead = manager(&pool, "lead").await;
        let created = create(&pool, lead, "New", "new@example.com").await;
        assert_eq!(current_managers(&pool, created.id).await, [lead]);
    })
    .await;
}

#[tokio::test]
async fn refuses_an_email_already_held_case_insensitively_and_writes_nothing() {
    with_migrated_pool(|pool, _| async move {
        let lead = manager(&pool, "lead").await;
        create(&pool, lead, "One", "one@example.com").await;
        let error = create_managed_person(&pool, lead, "Two", "ONE@example.com")
            .await
            .unwrap_err();
        assert!(
            matches!(error, AccessError::PersonEmailConflict),
            "{error:?}"
        );
        assert!(std::error::Error::source(&error).is_none());
        assert_eq!(list_managed_persons(&pool, lead).await.unwrap().len(), 1);
    })
    .await;
}

// was_manager_of

#[tokio::test]
async fn names_only_managers_whose_attachment_to_the_person_has_ended() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let to = manager(&pool, "to").await;
        let never = manager(&pool, "never").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        hand_over(&pool, moved.id, from, "to@example.com")
            .await
            .unwrap();

        assert!(was_manager_of(&pool, moved.id, from).await.unwrap());
        assert!(!was_manager_of(&pool, moved.id, to).await.unwrap());
        assert!(!was_manager_of(&pool, moved.id, never).await.unwrap());
    })
    .await;
}

// find_managed_person and update_managed_person

fn changes(display_name: Option<&str>, email: Option<&str>) -> PersonChanges {
    PersonChanges {
        display_name: display_name.map(str::to_owned),
        email: email.map(str::to_owned),
    }
}

#[tokio::test]
async fn read_and_update_a_person_only_for_their_current_manager() {
    with_migrated_pool(|pool, _| async move {
        let lead = manager(&pool, "lead").await;
        let other = manager(&pool, "other").await;
        let kept = create(&pool, lead, "Kept", "kept@example.com").await;

        let found = find_managed_person(&pool, lead, kept.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.display_name, "Kept");
        assert_eq!(
            find_managed_person(&pool, other, kept.id).await.unwrap(),
            None
        );
        let taken = changes(Some("Taken"), None);
        assert_eq!(
            update_managed_person(&pool, other, kept.id, &taken)
                .await
                .unwrap(),
            None
        );
        let new_email = changes(None, Some("new@example.com"));
        let updated = update_managed_person(&pool, lead, kept.id, &new_email)
            .await
            .unwrap();
        let updated = updated.unwrap();
        assert_eq!(
            (updated.display_name.as_str(), updated.email.as_str()),
            ("Kept", "new@example.com")
        );
        // No change at all reads the person, still only for their manager.
        let none = PersonChanges::default();
        let unchanged = update_managed_person(&pool, lead, kept.id, &none)
            .await
            .unwrap();
        assert_eq!(unchanged, Some(updated));
        assert_eq!(
            update_managed_person(&pool, other, kept.id, &none)
                .await
                .unwrap(),
            None
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_to_change_the_email_of_a_person_who_signs_in_keeping_other_changes_possible() {
    with_migrated_pool(|pool, _| async move {
        let lead = manager(&pool, "lead").await;
        let report = manager(&pool, "report").await;
        attach(&pool, report, lead).await.unwrap();

        let squat = changes(None, Some("squat@example.com"));
        let error = update_managed_person(&pool, lead, report, &squat)
            .await
            .unwrap_err();
        assert!(matches!(error, AccessError::LinkedPersonEmail), "{error:?}");
        let rename = changes(Some("Report Renamed"), Some("REPORT@example.com"));
        let renamed = update_managed_person(&pool, lead, report, &rename)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(renamed.display_name, "Report Renamed");
        assert_eq!(renamed.email, "REPORT@example.com");
    })
    .await;
}

#[tokio::test]
async fn refuses_an_email_held_by_another_person() {
    with_migrated_pool(|pool, _| async move {
        let lead = manager(&pool, "lead").await;
        let kept = create(&pool, lead, "Kept", "kept@example.com").await;
        let held = changes(None, Some("LEAD@example.com"));
        let error = update_managed_person(&pool, lead, kept.id, &held)
            .await
            .unwrap_err();
        assert!(
            matches!(error, AccessError::PersonEmailConflict),
            "{error:?}"
        );
    })
    .await;
}

// hand_over_person

#[tokio::test]
async fn ends_the_attachment_and_opens_the_new_one_at_the_same_instant_keeping_history() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let to = manager(&pool, "to").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        hand_over(&pool, moved.id, from, "to@example.com")
            .await
            .unwrap();

        let history: Vec<(Uuid, OffsetDateTime, Option<OffsetDateTime>)> = sqlx::query_as(
            "select manager_id, started_at, ended_at from core.manager_attachment
             where person_id = $1 order by started_at",
        )
        .bind(moved.id)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            history.iter().map(|row| row.0).collect::<Vec<_>>(),
            [from, to]
        );
        assert_eq!(history[0].2, Some(history[1].1));
        assert_eq!(history[1].2, None);
    })
    .await;
}

#[tokio::test]
async fn hands_over_in_the_callers_transaction_with_the_ids_it_changed() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let to = manager(&pool, "to").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        let mut tx = pool.begin().await.unwrap();
        let handover = Handover {
            person_id: moved.id,
            from_manager_id: from,
            to_manager_email: "to@example.com".to_owned(),
        };
        let handed_over = hand_over_person(&mut tx, &handover).await.unwrap();
        // Same transaction: the new attachment is visible before the commit.
        assert_eq!(
            current_manager_of(&mut *tx, moved.id).await.unwrap(),
            Some(to)
        );
        tx.commit().await.unwrap();
        let expected = PersonHandedOver {
            person_id: moved.id,
            previous_manager_id: from,
            new_manager_id: to,
        };
        assert_eq!(handed_over, expected);
    })
    .await;
}

#[tokio::test]
async fn rolls_the_handover_back_when_the_caller_does_not_commit() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        manager(&pool, "to").await;
        let kept = create(&pool, from, "Kept", "kept@example.com").await;
        let mut tx = pool.begin().await.unwrap();
        let handover = Handover {
            person_id: kept.id,
            from_manager_id: from,
            to_manager_email: "to@example.com".to_owned(),
        };
        hand_over_person(&mut tx, &handover).await.unwrap();
        // What the caller writes next fails: it drops the transaction.
        drop(tx);
        assert!(is_managed_by(&pool, kept.id, from).await.unwrap());
    })
    .await;
}

#[tokio::test]
async fn refuses_a_claim_by_the_new_manager_only_the_current_manager_hands_over() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let to = manager(&pool, "to").await;
        let kept = create(&pool, from, "Kept", "kept@example.com").await;
        let claim = hand_over(&pool, kept.id, to, "to@example.com").await;
        assert_eq!(refusal(claim), HandoverRefusal::NotCurrentManager);
        manager(&pool, "other").await;
        let claim = hand_over(&pool, kept.id, to, "other@example.com").await;
        assert_eq!(refusal(claim), HandoverRefusal::NotCurrentManager);
        assert_eq!(current_managers(&pool, kept.id).await, [from]);
    })
    .await;
}

#[tokio::test]
async fn names_the_new_manager_by_account_email_in_any_letter_case() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let to = manager(&pool, "to").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        hand_over(&pool, moved.id, from, "To@Example.COM")
            .await
            .unwrap();
        assert_eq!(current_managers(&pool, moved.id).await, [to]);
    })
    .await;
}

#[tokio::test]
async fn refuses_an_email_with_no_manager_account_a_plain_person_or_no_one() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        sqlx::query("insert into core.person (display_name, email) values ('Plain', $1)")
            .bind("plain@example.com")
            .execute(&pool)
            .await
            .unwrap();
        for email in ["plain@example.com", "nobody@example.com"] {
            let refused = hand_over(&pool, moved.id, from, email).await;
            assert_eq!(
                refusal(refused),
                HandoverRefusal::NewManagerNotEligible,
                "{email}"
            );
        }
        assert_eq!(current_managers(&pool, moved.id).await, [from]);
        // A caller who is not the manager learns nothing about which emails have accounts.
        let outsider = manager(&pool, "outsider").await;
        let refused = hand_over(&pool, moved.id, outsider, "plain@example.com").await;
        assert_eq!(refusal(refused), HandoverRefusal::NotCurrentManager);
    })
    .await;
}

#[tokio::test]
async fn refuses_the_caller_themself_and_the_person_handed_over_writing_nothing() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let lead = manager(&pool, "lead").await;
        attach(&pool, lead, from).await.unwrap();
        for email in ["FROM@example.com", "lead@example.com"] {
            let refused = hand_over(&pool, lead, from, email).await;
            assert_eq!(
                refusal(refused),
                HandoverRefusal::NewManagerNotEligible,
                "{email}"
            );
        }
        let rows: Vec<Option<OffsetDateTime>> =
            sqlx::query_scalar("select ended_at from core.manager_attachment where person_id = $1")
                .bind(lead)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(rows, [None]);
    })
    .await;
}

#[tokio::test]
async fn ends_the_open_memberships_in_the_previous_managers_teams_only() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        let to = manager(&pool, "to").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        let mut teams = Vec::new();
        for owner in [Some(from), Some(to), None] {
            let team: Uuid = sqlx::query_scalar(
                "insert into core.team (name, manager_person_id) values ('T', $1) returning id",
            )
            .bind(owner)
            .fetch_one(&pool)
            .await
            .unwrap();
            sqlx::query("insert into core.team_membership (team_id, person_id) values ($1, $2)")
                .bind(team)
                .bind(moved.id)
                .execute(&pool)
                .await
                .unwrap();
            teams.push(team);
        }
        hand_over(&pool, moved.id, from, "to@example.com")
            .await
            .unwrap();

        let ended_at: Option<OffsetDateTime> = sqlx::query_scalar(
            "select ended_at from core.manager_attachment where person_id = $1 and manager_id = $2",
        )
        .bind(moved.id)
        .bind(from)
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut memberships = Vec::new();
        for team in &teams {
            let ended: Option<OffsetDateTime> =
                sqlx::query_scalar("select ended_at from core.team_membership where team_id = $1")
                    .bind(team)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            memberships.push(ended);
        }
        assert_eq!(memberships, [ended_at, None, None]);
    })
    .await;
}

#[tokio::test]
async fn refuses_a_handover_that_closes_a_cycle_at_any_depth() {
    with_migrated_pool(|pool, _| async move {
        // top manages a, a manages b, b manages c; handing a over to c closes a -> c -> b -> a.
        let top = manager(&pool, "top").await;
        let a = manager(&pool, "a").await;
        let b = manager(&pool, "b").await;
        let c = manager(&pool, "c").await;
        attach(&pool, a, top).await.unwrap();
        attach(&pool, b, a).await.unwrap();
        attach(&pool, c, b).await.unwrap();
        let error = hand_over(&pool, a, top, "c@example.com").await.unwrap_err();
        assert!(matches!(error, AccessError::ManagerCycle), "{error:?}");
        assert_eq!(current_managers(&pool, a).await, [top]);
    })
    .await;
}

#[tokio::test]
async fn lets_only_one_of_two_concurrent_handovers_of_the_same_person_succeed() {
    with_migrated_pool(|pool, _| async move {
        let from = manager(&pool, "from").await;
        manager(&pool, "one").await;
        manager(&pool, "two").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        let (one, two) = tokio::join!(
            hand_over(&pool, moved.id, from, "one@example.com"),
            hand_over(&pool, moved.id, from, "two@example.com"),
        );
        let (succeeded, failed): (Vec<_>, Vec<_>) = [one, two].into_iter().partition(Result::is_ok);
        assert_eq!(succeeded.len(), 1);
        let failed = failed.into_iter().next().unwrap();
        assert!(
            matches!(failed, Err(AccessError::HandoverRefused(_))),
            "{failed:?}"
        );
        assert_eq!(current_managers(&pool, moved.id).await.len(), 1);
    })
    .await;
}

/// Waits until `expected` advisory-lock waiters queue in this database.
async fn wait_for_advisory_waiters(holder: &mut PgConnection, expected: i64) {
    for _ in 0..200 {
        // pg_locks is cluster-wide: count only this database's waiters, not another test's.
        let waiting: i64 = sqlx::query_scalar(
            "select count(*) from pg_locks where locktype = 'advisory' and not granted
             and database = (select oid from pg_database where datname = current_database())",
        )
        .fetch_one(&mut *holder)
        .await
        .unwrap();
        if waiting >= expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("fewer than {expected} writers waited on the lock");
}

#[tokio::test]
async fn lets_only_one_of_two_concurrent_handovers_that_together_form_a_cycle_succeed() {
    with_migrated_pool(|pool, url| async move {
        let top = manager(&pool, "top").await;
        let a = manager(&pool, "a").await;
        let b = manager(&pool, "b").await;
        attach(&pool, a, top).await.unwrap();
        attach(&pool, b, top).await.unwrap();

        // Hold the trigger's lock so both handovers reach it, each with its update done.
        let mut holder = PgConnection::connect(&url).await.unwrap();
        let mut held = holder.begin().await.unwrap();
        sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.manager_attachment_cycle'))")
            .execute(&mut *held)
            .await
            .unwrap();
        let first = tokio::spawn({
            let pool = pool.clone();
            async move { hand_over(&pool, a, top, "b@example.com").await }
        });
        let second = tokio::spawn({
            let pool = pool.clone();
            async move { hand_over(&pool, b, top, "a@example.com").await }
        });
        wait_for_advisory_waiters(&mut held, 2).await;
        held.commit().await.unwrap();
        let results = [first.await.unwrap(), second.await.unwrap()];
        holder.close().await.unwrap();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        let failed = results.iter().find(|result| result.is_err()).unwrap();
        assert!(
            matches!(failed, Err(AccessError::ManagerCycle)),
            "{failed:?}"
        );
    })
    .await;
}

// people write lock

/// Holds the people-write lock in an open transaction on its own connection.
async fn hold_people_lock(url: &str) -> PgConnection {
    let mut client = PgConnection::connect(url).await.unwrap();
    sqlx::query("begin").execute(&mut client).await.unwrap();
    sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
        .execute(&mut client)
        .await
        .unwrap();
    client
}

async fn release(mut client: PgConnection) {
    sqlx::query("commit").execute(&mut client).await.unwrap();
    client.close().await.unwrap();
}

/// Whether `run` settled within 300 ms while another connection held the people lock; `run`
/// must then finish once the lock is released.
async fn settles_while_locked<T, E>(
    url: &str,
    run: impl Future<Output = Result<T, E>> + Send + 'static,
) -> bool
where
    T: Send + 'static,
    E: std::fmt::Debug + Send + 'static,
{
    let lock = hold_people_lock(url).await;
    let task = tokio::spawn(run);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let early = task.is_finished();
    release(lock).await;
    task.await.unwrap().unwrap();
    early
}

#[tokio::test]
async fn makes_create_managed_person_and_hand_over_person_queue_behind_a_csv_import() {
    with_migrated_pool(|pool, url| async move {
        let from = manager(&pool, "from").await;
        manager(&pool, "to").await;
        let moved = create(&pool, from, "Moved", "moved@example.com").await;
        let creating = {
            let pool = pool.clone();
            async move { create_managed_person(&pool, from, "Other", "other@example.com").await }
        };
        assert!(!settles_while_locked(&url, creating).await);
        let handing_over = {
            let pool = pool.clone();
            async move { hand_over(&pool, moved.id, from, "to@example.com").await }
        };
        assert!(!settles_while_locked(&url, handing_over).await);
    })
    .await;
}

#[tokio::test]
async fn fails_with_people_writes_busy_when_the_lock_is_not_granted_within_the_bound() {
    with_migrated_pool(|pool, url| async move {
        let boss = manager(&pool, "boss").await;
        let lock = hold_people_lock(&url).await;
        let started = Instant::now();
        let outcome = create_managed_person(&pool, boss, "Late", "late@example.com").await;
        let waited = started.elapsed();
        release(lock).await;
        let error = outcome.unwrap_err();
        assert!(
            matches!(error, AccessError::PeopleLock(PeopleLockError::Busy)),
            "{error:?}"
        );
        assert!(waited < Duration::from_secs(15), "{waited:?}");
    })
    .await;
}

#[tokio::test]
async fn makes_a_first_sign_in_queue_behind_a_csv_import() {
    with_migrated_pool(|pool, url| async move {
        let signing_in = async move {
            let identity = OidcIdentity {
                subject: "sub-late".to_owned(),
                email: "late@example.com".to_owned(),
                display_name: "late".to_owned(),
            };
            upsert_account_from_oidc(&pool, &identity).await
        };
        assert!(!settles_while_locked(&url, signing_in).await);
    })
    .await;
}

// manager_attachment_no_cycle trigger

#[tokio::test]
async fn the_trigger_refuses_any_write_that_closes_a_cycle_and_allows_ending_or_chaining() {
    with_migrated_pool(|pool, _| async move {
        let a = manager(&pool, "a").await;
        let b = manager(&pool, "b").await;
        let c = manager(&pool, "c").await;
        attach(&pool, b, a).await.unwrap();
        attach(&pool, c, b).await.unwrap();
        let error = attach(&pool, a, c).await.unwrap_err();
        let error = error.as_database_error().unwrap();
        assert_eq!(error.code().as_deref(), Some("23514"));
        assert_eq!(error.constraint(), Some("manager_attachment_no_cycle"));

        // Once c's attachment to b ends, a under c is a plain chain.
        sqlx::query("update core.manager_attachment set ended_at = now() where person_id = $1")
            .bind(c)
            .execute(&pool)
            .await
            .unwrap();
        attach(&pool, a, c).await.unwrap();
        assert_eq!(current_managers(&pool, a).await, [c]);
    })
    .await;
}

// is_team_owner

#[tokio::test]
async fn is_team_owner_only_for_the_manager_who_owns_the_team() {
    with_migrated_pool(|pool, _| async move {
        let owner = manager(&pool, "owner").await;
        let other = manager(&pool, "other").await;
        let insert = "insert into core.team (name, manager_person_id) values ($1, $2) returning id";
        let owned: Uuid = sqlx::query_scalar(insert)
            .bind("Owned")
            .bind(Some(owner))
            .fetch_one(&pool)
            .await
            .unwrap();
        let unowned: Uuid = sqlx::query_scalar(insert)
            .bind("Unowned")
            .bind(None::<Uuid>)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(is_team_owner(&pool, owned, owner).await.unwrap());
        assert!(!is_team_owner(&pool, owned, other).await.unwrap());
        assert!(!is_team_owner(&pool, unowned, owner).await.unwrap());
    })
    .await;
}
