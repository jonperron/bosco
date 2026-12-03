//! The people CSV import, case for case with
//! `packages/db/test/people-import.integration.test.ts`. The cases share one database and run
//! in order, as there: each builds on the people the previous ones wrote.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::time::Duration;

use bosco_db::people_import::{
    PeopleCsvProblem, PeopleImportError, PeopleImportResult, import_people_csv,
};
use common::with_migrated_pool;
use sqlx::{Connection, PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

// Fictitious records on the reserved example.com domain (RFC 2606).
fn csv(rows: &[&str]) -> String {
    let mut lines = vec!["display_name,email,manager_email"];
    lines.extend_from_slice(rows);
    lines.join("\r\n")
}

fn result(created: usize, updated: usize, managers_changed: usize) -> PeopleImportResult {
    PeopleImportResult {
        created,
        updated,
        managers_changed,
    }
}

async fn id_of(pool: &PgPool, email: &str) -> Uuid {
    sqlx::query_scalar("select id from core.person where email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|_| panic!("no person {email}"))
}

type Attachment = (Uuid, OffsetDateTime, Option<OffsetDateTime>);

/// The person's attachments: manager, start, end, oldest first.
async fn attachments_of(pool: &PgPool, email: &str) -> Vec<Attachment> {
    sqlx::query_as(
        "select manager_id, started_at, ended_at from core.manager_attachment
         where person_id = $1 order by started_at",
    )
    .bind(id_of(pool, email).await)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn totals(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "select (select count(*) from core.person), (select count(*) from core.manager_attachment)",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn import_people_csv_cases() {
    with_migrated_pool(|pool, url| async move {
        creates_people_and_attaches_each_to_a_manager_listed_later(&pool).await;
        upserts_on_email_without_duplicating_or_closing_attachments(&pool).await;
        changes_a_manager_by_ending_the_open_attachment_and_opening_a_new_one(&pool).await;
        attaches_to_a_manager_in_the_database_but_absent_from_the_file(&pool).await;
        rejects_an_unknown_manager_writing_nothing(&pool).await;
        rejects_a_file_that_closes_a_manager_cycle_writing_nothing(&pool).await;
        rejects_an_invalid_file_before_touching_the_database(&pool).await;
        runs_concurrent_imports_one_after_the_other(&pool).await;
        dates_a_manager_change_from_when_the_import_got_the_lock(&pool, &url).await;
        rolls_the_whole_file_back_when_the_database_refuses_one_change(&pool).await;
    })
    .await;
}

async fn creates_people_and_attaches_each_to_a_manager_listed_later(pool: &PgPool) {
    let imported = import_people_csv(
        pool,
        &csv(&[
            "Bo Beta,bo@example.com,ada@example.com",
            "Ada Alpha,ada@example.com,",
            "Cy Gamma,cy@example.com,ADA@EXAMPLE.COM",
        ]),
    )
    .await
    .unwrap();
    assert_eq!(imported, result(3, 0, 2));
    let ada = id_of(pool, "ada@example.com").await;
    let bo = attachments_of(pool, "bo@example.com").await;
    assert_eq!(bo.len(), 1);
    assert_eq!((bo[0].0, bo[0].2), (ada, None));
    assert_eq!(attachments_of(pool, "ada@example.com").await, []);
}

async fn upserts_on_email_without_duplicating_or_closing_attachments(pool: &PgPool) {
    let before = totals(pool).await;
    let imported = import_people_csv(
        pool,
        &csv(&[
            "Bo Beta,BO@example.com,ada@example.com",
            "Ada A. Alpha,ada@example.com,",
        ]),
    )
    .await
    .unwrap();
    assert_eq!(imported, result(0, 1, 0));
    assert_eq!(totals(pool).await, before);
    let name: String =
        sqlx::query_scalar("select display_name from core.person where email = 'ada@example.com'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(name, "Ada A. Alpha");
}

async fn changes_a_manager_by_ending_the_open_attachment_and_opening_a_new_one(pool: &PgPool) {
    let imported = import_people_csv(pool, &csv(&["Bo Beta,bo@example.com,cy@example.com"]))
        .await
        .unwrap();
    assert_eq!(imported, result(0, 0, 1));
    let attachments = attachments_of(pool, "bo@example.com").await;
    let [previous, current] = attachments.as_slice() else {
        panic!("expected two attachments: {attachments:?}");
    };
    assert_eq!(previous.0, id_of(pool, "ada@example.com").await);
    assert_eq!(current.0, id_of(pool, "cy@example.com").await);
    // Back to back: the old period ends exactly when the new one starts.
    assert_eq!(previous.2, Some(current.1));
    assert_eq!(current.2, None);
    let open: i64 =
        sqlx::query_scalar("select count(*) from core.manager_attachment where ended_at is null")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(open, 2);
}

async fn attaches_to_a_manager_in_the_database_but_absent_from_the_file(pool: &PgPool) {
    import_people_csv(pool, &csv(&["Di Delta,di@example.com,Ada@Example.com"]))
        .await
        .unwrap();
    let di = attachments_of(pool, "di@example.com").await;
    assert_eq!(di.len(), 1);
    assert_eq!(
        (di[0].0, di[0].2),
        (id_of(pool, "ada@example.com").await, None)
    );
}

async fn rejects_an_unknown_manager_writing_nothing(pool: &PgPool) {
    let before = totals(pool).await;
    let error = import_people_csv(
        pool,
        &csv(&[
            "Ed Epsilon,ed@example.com,",
            "Fy Phi,fy@example.com,nobody@example.com",
        ]),
    )
    .await
    .unwrap_err();
    let PeopleImportError::Csv(error) = error else {
        panic!("expected a PeopleCsvError: {error:?}");
    };
    assert_eq!(
        error.problems,
        [PeopleCsvProblem {
            line: 3,
            message: "manager_email matches no one in the file or the database".to_owned(),
        }]
    );
    assert_eq!(totals(pool).await, before);
}

async fn rejects_a_file_that_closes_a_manager_cycle_writing_nothing(pool: &PgPool) {
    let before = totals(pool).await;
    let error = import_people_csv(
        pool,
        &csv(&[
            "Hal Eta,hal@example.com,ivy@example.com",
            "Ivy Kappa,ivy@example.com,hal@example.com",
        ]),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, PeopleImportError::ManagerCycle),
        "{error:?}"
    );
    assert_eq!(totals(pool).await, before);
}

async fn rejects_an_invalid_file_before_touching_the_database(pool: &PgPool) {
    let before = totals(pool).await;
    let error = import_people_csv(
        pool,
        &csv(&["Ed Epsilon,ed@example.com,", "Ed Again,ED@example.com,"]),
    )
    .await
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("line 3: email duplicates line 2"),
        "{error}"
    );
    assert_eq!(totals(pool).await, before);
}

async fn runs_concurrent_imports_one_after_the_other(pool: &PgPool) {
    // Open the connections first, so the imports overlap instead of waiting on connects.
    let warming: Vec<_> = (0..6)
        .map(|_| {
            let pool = pool.clone();
            tokio::spawn(async move {
                sqlx::query("select pg_sleep(0.05)")
                    .execute(&pool)
                    .await
                    .unwrap();
            })
        })
        .collect();
    for task in warming {
        task.await.unwrap();
    }
    let importing: Vec<_> = ["Ivy Kappa", "Ivy K.", "Ivy", "I. Kappa", "Ivy Kap", "IK"]
        .into_iter()
        .map(|name| {
            let pool = pool.clone();
            tokio::spawn(async move {
                import_people_csv(&pool, &csv(&[&format!("{name},ivy@example.com,")])).await
            })
        })
        .collect();
    let mut created = Vec::new();
    for task in importing {
        created.push(task.await.unwrap().unwrap().created);
    }
    created.sort_unstable();
    assert_eq!(created, [0, 0, 0, 0, 0, 1]);
    let ivy: i64 =
        sqlx::query_scalar("select count(*) from core.person where email = 'ivy@example.com'")
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(ivy, 1);
}

async fn dates_a_manager_change_from_when_the_import_got_the_lock(pool: &PgPool, url: &str) {
    // An import that began earlier but waited on the lock must not end a newer attachment
    // before it started (manager_attachment_period_order).
    let mut holder = PgConnection::connect(url).await.unwrap();
    sqlx::query("begin").execute(&mut holder).await.unwrap();
    sqlx::query("select pg_advisory_xact_lock(hashtext('bosco.people_import'))")
        .execute(&mut holder)
        .await
        .unwrap();
    let waiting = tokio::spawn({
        let pool = pool.clone();
        async move { import_people_csv(&pool, &csv(&["Bo Beta,bo@example.com,ada@example.com"])).await }
    });
    // Release only once the import is queued on the lock, then a little later.
    for attempt in 0.. {
        // pg_locks is cluster-wide: count only this database's waiters, not another test's.
        let waiters: i64 = sqlx::query_scalar(
            "select count(*) from pg_locks where locktype = 'advisory' and not granted
             and database = (select oid from pg_database where datname = current_database())",
        )
        .fetch_one(&mut holder)
        .await
        .unwrap();
        if waiters == 1 {
            break;
        }
        assert!(attempt < 200, "the import never queued on the lock");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let released = OffsetDateTime::now_utc();
    sqlx::query("commit").execute(&mut holder).await.unwrap();
    holder.close().await.unwrap();
    assert_eq!(waiting.await.unwrap().unwrap(), result(0, 0, 1));
    let attachments = attachments_of(pool, "bo@example.com").await;
    let [_, previous, current] = attachments.as_slice() else {
        panic!("expected three attachments: {attachments:?}");
    };
    assert!(
        current.1 >= released - Duration::from_millis(50),
        "{current:?} started before the release at {released}"
    );
    assert_eq!(previous.2, Some(current.1));
}

async fn rolls_the_whole_file_back_when_the_database_refuses_one_change(pool: &PgPool) {
    // An open attachment that starts in the future cannot be ended now.
    let gil: Uuid = sqlx::query_scalar(
        "insert into core.person (display_name, email) values ('Gil Iota', 'gil@example.com')
         returning id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into core.manager_attachment (person_id, manager_id, started_at)
         values ($1, $2, '2999-01-01T00:00:00Z')",
    )
    .bind(gil)
    .bind(id_of(pool, "ada@example.com").await)
    .execute(pool)
    .await
    .unwrap();
    let before = totals(pool).await;
    let outcome = import_people_csv(
        pool,
        &csv(&[
            "Ed Epsilon,ed@example.com,",
            "Gil Iota,gil@example.com,bo@example.com",
        ]),
    )
    .await;
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(totals(pool).await, before);
}
