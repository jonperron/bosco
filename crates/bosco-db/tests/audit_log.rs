//! The audit log, case for case with `packages/db/test/audit-log.integration.test.ts`, plus the
//! retention purge (`deleteAuditEntriesBefore`, tested through the API on the Nest side).
// The helpers below are test code too; clippy.toml's in-tests allowance only covers `#[test]`s.
#![allow(clippy::unwrap_used)]

mod common;

use bosco_db::audit_log::{
    AuditAction, AuditEntry, append_audit_entry, delete_audit_entries_before,
};
use common::with_migrated_pool;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

type Row = (
    Uuid,
    OffsetDateTime,
    Option<Uuid>,
    String,
    Option<Uuid>,
    Option<String>,
    Option<String>,
);

async fn rows(pool: &PgPool) -> Vec<Row> {
    sqlx::query_as(
        "select id, occurred_at, actor_person_id, action, subject_person_id, module, purpose
         from core.audit_log order by occurred_at",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

// Fictitious records on the reserved example.com domain (RFC 2606).
async fn new_person(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar("insert into core.person (display_name, email) values ($1, $2) returning id")
        .bind(name)
        .bind(format!("{}@example.com", name.to_lowercase()))
        .fetch_one(pool)
        .await
        .unwrap()
}

fn entry(actor: Option<Uuid>, action: AuditAction) -> AuditEntry {
    AuditEntry {
        actor_person_id: actor,
        action,
        subject_person_id: None,
        module: None,
        purpose: None,
    }
}

#[tokio::test]
async fn appends_an_entry_timestamped_by_the_database() {
    with_migrated_pool(|pool, _| async move {
        let actor = new_person(&pool, "Actor").await;
        let before: OffsetDateTime = sqlx::query_scalar("select now()")
            .fetch_one(&pool)
            .await
            .unwrap();
        let appended = AuditEntry {
            module: Some("notes".to_owned()),
            purpose: Some("note:1".to_owned()),
            ..entry(Some(actor), AuditAction::Decrypt)
        };
        append_audit_entry(&pool, &appended).await.unwrap();
        let found = rows(&pool).await;
        assert_eq!(found.len(), 1);
        let (_, occurred_at, actor_id, action, subject, module, purpose) = found[0].clone();
        assert!(occurred_at >= before, "{occurred_at} < {before}");
        assert_eq!(
            (actor_id, action.as_str(), subject),
            (Some(actor), "decrypt", None)
        );
        assert_eq!(
            (module.as_deref(), purpose.as_deref()),
            (Some("notes"), Some("note:1"))
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_an_action_outside_the_closed_set() {
    with_migrated_pool(|pool, _| async move {
        let actor = new_person(&pool, "Actor").await;
        let error =
            sqlx::query("insert into core.audit_log (actor_person_id, action) values ($1, 'peek')")
                .bind(actor)
                .execute(&pool)
                .await
                .unwrap_err();
        let code = error.as_database_error().and_then(|db| db.code());
        assert_eq!(code.as_deref(), Some("23514"), "{error:?}");
    })
    .await;
}

#[tokio::test]
async fn records_a_system_action_with_no_actor() {
    with_migrated_pool(|pool, _| async move {
        append_audit_entry(&pool, &entry(None, AuditAction::Decrypt))
            .await
            .unwrap();
        let found = rows(&pool).await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].2, None);
    })
    .await;
}

#[tokio::test]
async fn keeps_the_rows_of_a_person_once_that_person_is_deleted_no_foreign_key() {
    with_migrated_pool(|pool, _| async move {
        let actor = new_person(&pool, "Actor").await;
        let subject = new_person(&pool, "Subject").await;
        let appended = AuditEntry {
            subject_person_id: Some(subject),
            ..entry(Some(actor), AuditAction::Decrypt)
        };
        append_audit_entry(&pool, &appended).await.unwrap();
        for id in [subject, actor] {
            sqlx::query("delete from core.person where id = $1")
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        let found = rows(&pool).await;
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].2, found[0].4), (Some(actor), Some(subject)));
    })
    .await;
}

// Rust-only cases.

#[tokio::test]
async fn every_action_is_one_the_database_accepts() {
    with_migrated_pool(|pool, _| async move {
        for action in AuditAction::ALL {
            append_audit_entry(&pool, &entry(None, action))
                .await
                .unwrap();
        }
        let mut stored: Vec<String> = rows(&pool).await.into_iter().map(|row| row.3).collect();
        stored.sort();
        let mut expected: Vec<&str> = AuditAction::ALL.iter().map(|a| a.as_str()).collect();
        expected.sort_unstable();
        assert_eq!(stored, expected);
    })
    .await;
}

#[tokio::test]
async fn the_retention_purge_deletes_only_the_entries_older_than_the_cutoff() {
    with_migrated_pool(|pool, _| async move {
        append_audit_entry(&pool, &entry(None, AuditAction::Export))
            .await
            .unwrap();
        append_audit_entry(&pool, &entry(None, AuditAction::Erase))
            .await
            .unwrap();
        sqlx::query(
            "update core.audit_log set occurred_at = now() - interval '10 days'
             where action = 'export'",
        )
        .execute(&pool)
        .await
        .unwrap();
        let cutoff = OffsetDateTime::now_utc() - Duration::days(5);
        assert_eq!(delete_audit_entries_before(&pool, cutoff).await.unwrap(), 1);
        let left: Vec<String> = rows(&pool).await.into_iter().map(|row| row.3).collect();
        assert_eq!(left, ["erase"]);
        assert_eq!(delete_audit_entries_before(&pool, cutoff).await.unwrap(), 0);
    })
    .await;
}
