//! Accounts and sessions, case for case with `packages/db/test/auth.integration.test.ts`.
// The helpers below are test code too; clippy.toml's in-tests allowance only covers `#[test]`s.
#![allow(clippy::unwrap_used)]

mod common;

use bosco_db::accounts::{AccountError, OidcIdentity, upsert_account_from_oidc};
use bosco_db::sessions::{
    SessionError, create_session, delete_account_sessions, delete_expired_sessions, delete_session,
    find_session,
};
use common::with_migrated_pool;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

// Fictitious identities on the reserved example.com domain (RFC 2606).
fn identity(subject: &str, email: &str, display_name: &str) -> OidcIdentity {
    OidcIdentity {
        subject: subject.to_owned(),
        email: email.to_owned(),
        display_name: display_name.to_owned(),
    }
}

fn ada() -> OidcIdentity {
    identity("sub-ada", "ada@example.com", "Ada Alpha")
}

fn bo() -> OidcIdentity {
    identity("sub-bo", "bo@example.com", "Bo Beta")
}

fn sha256_hex(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Moves a session: created and expiring at these offsets from now (Postgres intervals).
async fn shift(pool: &PgPool, token: &str, created: &str, expires: &str) {
    sqlx::query(
        "update core.session set created_at = now() + $2::interval,
         expires_at = now() + $3::interval where token_hash = $1",
    )
    .bind(sha256_hex(token))
    .bind(created)
    .bind(expires)
    .execute(pool)
    .await
    .unwrap();
}

/// Moves a session into the past: created two hours ago, expired one hour ago.
async fn expire(pool: &PgPool, token: &str) {
    shift(pool, token, "-2 hours", "-1 hour").await;
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    let query = match table {
        "account" => "select count(*) from core.account",
        "session" => "select count(*) from core.session",
        _ => unreachable!("no count for {table}"),
    };
    sqlx::query_scalar(query).fetch_one(pool).await.unwrap()
}

async fn persons_with_email(pool: &PgPool, email: &str) -> Vec<(Uuid, String)> {
    sqlx::query_as("select id, display_name from core.person where lower(email) = lower($1)")
        .bind(email)
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn insert_person(pool: &PgPool, display_name: &str, email: &str) -> Uuid {
    sqlx::query_scalar("insert into core.person (display_name, email) values ($1, $2) returning id")
        .bind(display_name)
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

// upsert_account_from_oidc

#[tokio::test]
async fn creates_the_account_at_first_login() {
    with_migrated_pool(|pool, _| async move {
        let created = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        assert_eq!(created.oidc_subject, "sub-ada");
        assert_eq!(created.email, "ada@example.com");
        assert_eq!(created.display_name, "Ada Alpha");
        assert_eq!(count(&pool, "account").await, 1);
    })
    .await;
}

#[tokio::test]
async fn matches_on_the_subject_and_follows_an_email_and_name_change() {
    with_migrated_pool(|pool, _| async move {
        let first = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        let renamed = identity("sub-ada", "ada.alpha@example.com", "Ada A.");
        let renamed = upsert_account_from_oidc(&pool, &renamed).await.unwrap();
        assert_eq!(renamed.id, first.id);
        assert_eq!(renamed.email, "ada.alpha@example.com");
        assert_eq!(renamed.display_name, "Ada A.");
    })
    .await;
}

#[tokio::test]
async fn refuses_an_email_held_by_another_subject_ignoring_case_and_changes_nothing() {
    with_migrated_pool(|pool, _| async move {
        let held = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        let intruder = identity("sub-other", "ADA@example.com", "Other");
        let error = upsert_account_from_oidc(&pool, &intruder)
            .await
            .unwrap_err();
        assert!(matches!(error, AccountError::EmailConflict), "{error:?}");
        // The driver error's detail quotes the email: it must not travel with the error.
        assert!(std::error::Error::source(&error).is_none());
        let rows: Vec<(Uuid, String, String, OffsetDateTime)> =
            sqlx::query_as("select id, email, display_name, updated_at from core.account")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            rows,
            [(held.id, held.email, held.display_name, held.updated_at)]
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_an_email_change_onto_another_account() {
    with_migrated_pool(|pool, _| async move {
        upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        upsert_account_from_oidc(&pool, &bo()).await.unwrap();
        let moved = identity("sub-bo", "ada@example.com", "Bo Beta");
        let error = upsert_account_from_oidc(&pool, &moved).await.unwrap_err();
        assert!(matches!(error, AccountError::EmailConflict), "{error:?}");
    })
    .await;
}

#[tokio::test]
async fn passes_on_database_errors_other_than_an_email_conflict() {
    with_migrated_pool(|pool, _| async move {
        // Postgres text cannot hold NUL: the insert fails, but not on the email index.
        let nul = identity("sub-ada", "ada@example.com", "A\u{0}");
        let error = upsert_account_from_oidc(&pool, &nul).await.unwrap_err();
        assert!(matches!(error, AccountError::Query(_)), "{error:?}");
    })
    .await;
}

#[tokio::test]
async fn creates_one_account_when_the_same_first_login_arrives_twice_at_once() {
    with_migrated_pool(|pool, _| async move {
        let identity = ada();
        let (one, two) = tokio::join!(
            upsert_account_from_oidc(&pool, &identity),
            upsert_account_from_oidc(&pool, &identity),
        );
        assert_eq!(one.unwrap().id, two.unwrap().id);
    })
    .await;
}

// account to person link

#[tokio::test]
async fn creates_the_person_at_first_sign_in_and_links_the_account_to_it() {
    with_migrated_pool(|pool, _| async move {
        let created = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        let persons = persons_with_email(&pool, "ada@example.com").await;
        assert_eq!(persons.len(), 1);
        assert_eq!(persons[0].1, "Ada Alpha");
        assert_eq!(created.person_id, Some(persons[0].0));
    })
    .await;
}

#[tokio::test]
async fn links_to_the_person_whose_email_matches_regardless_of_case_creating_none() {
    with_migrated_pool(|pool, _| async move {
        let kept = insert_person(&pool, "Ada (kept by a manager)", "ADA@Example.com").await;
        let created = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        assert_eq!(created.person_id, Some(kept));
        assert_eq!(persons_with_email(&pool, "ada@example.com").await.len(), 1);
    })
    .await;
}

#[tokio::test]
async fn does_not_link_a_person_who_already_has_a_current_manager() {
    with_migrated_pool(|pool, _| async move {
        let boss = insert_person(&pool, "Boss", "boss@example.com").await;
        let colleague = insert_person(&pool, "Ada (kept by a manager)", "ada@example.com").await;
        sqlx::query("insert into core.manager_attachment (person_id, manager_id) values ($1, $2)")
            .bind(colleague)
            .bind(boss)
            .execute(&pool)
            .await
            .unwrap();
        let signed_in = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        // No person of its own either: the email is taken, so the account has no access.
        assert_eq!(signed_in.person_id, None);
        assert_eq!(persons_with_email(&pool, "ada@example.com").await.len(), 1);
        // Signing in again changes nothing, until the attachment ends.
        let again = identity("sub-ada", "ADA@Example.com", "Ada Alpha");
        let again = upsert_account_from_oidc(&pool, &again).await.unwrap();
        assert_eq!(again.person_id, None);
        sqlx::query("update core.manager_attachment set ended_at = now()")
            .execute(&pool)
            .await
            .unwrap();
        let linked = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        assert_eq!(linked.person_id, Some(colleague));
    })
    .await;
}

#[tokio::test]
async fn links_a_person_whose_only_attachment_has_ended() {
    with_migrated_pool(|pool, _| async move {
        let boss = insert_person(&pool, "Boss", "boss@example.com").await;
        let former = insert_person(&pool, "Ada (former report)", "ada@example.com").await;
        sqlx::query(
            "insert into core.manager_attachment (person_id, manager_id, started_at, ended_at)
             values ($1, $2, '2024-01-01T00:00:00Z', '2025-01-01T00:00:00Z')",
        )
        .bind(former)
        .bind(boss)
        .execute(&pool)
        .await
        .unwrap();
        let signed_in = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        assert_eq!(signed_in.person_id, Some(former));
    })
    .await;
}

#[tokio::test]
async fn links_an_account_created_before_the_link_existed_at_its_next_sign_in() {
    with_migrated_pool(|pool, _| async move {
        sqlx::query(
            "insert into core.account (oidc_subject, email, display_name) values ($1, $2, 'A')",
        )
        .bind("sub-ada")
        .bind("ada@example.com")
        .execute(&pool)
        .await
        .unwrap();
        let signed_in = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        assert!(signed_in.person_id.is_some());
    })
    .await;
}

#[tokio::test]
async fn keeps_the_link_when_the_account_email_changes() {
    with_migrated_pool(|pool, _| async move {
        let first = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        let renamed = identity("sub-ada", "ada.new@example.com", "Ada Alpha");
        let renamed = upsert_account_from_oidc(&pool, &renamed).await.unwrap();
        assert_eq!(renamed.person_id, first.person_id);
    })
    .await;
}

#[tokio::test]
async fn refuses_a_sign_in_whose_person_is_already_linked_to_another_account() {
    with_migrated_pool(|pool, _| async move {
        upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        let renamed = identity("sub-ada", "ada.new@example.com", "Ada Alpha");
        upsert_account_from_oidc(&pool, &renamed).await.unwrap();
        let squatter = identity("sub-bo", "ada@example.com", "Bo Beta");
        let error = upsert_account_from_oidc(&pool, &squatter)
            .await
            .unwrap_err();
        assert!(matches!(error, AccountError::PersonLinked), "{error:?}");
        assert!(std::error::Error::source(&error).is_none());
        assert_eq!(count(&pool, "account").await, 1);
    })
    .await;
}

// sessions

#[tokio::test]
async fn returns_a_random_token_once_and_stores_only_its_sha256_hash() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        let first = create_session(&pool, id, 3600).await.unwrap();
        let second = create_session(&pool, id, 3600).await.unwrap();
        for token in [&first.token, &second.token] {
            assert_eq!(token.len(), 43, "{token}");
            assert!(
                token
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            );
        }
        assert_ne!(first.token, second.token);

        let mut hashes: Vec<String> =
            sqlx::query_scalar("select token_hash from core.session where account_id = $1")
                .bind(id)
                .fetch_all(&pool)
                .await
                .unwrap();
        hashes.sort();
        let mut expected = vec![sha256_hex(&first.token), sha256_hex(&second.token)];
        expected.sort();
        assert_eq!(hashes, expected);
    })
    .await;
}

#[tokio::test]
async fn finds_a_valid_session_with_its_account_and_expires_it_after_its_lifetime() {
    with_migrated_pool(|pool, _| async move {
        let created = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        let session = create_session(&pool, created.id, 3600).await.unwrap();
        let lifetime = session.expires_at - OffsetDateTime::now_utc();
        // Database and test clocks may differ by a few seconds.
        assert!((lifetime.whole_seconds() - 3600).abs() < 10, "{lifetime}");

        let found = find_session(&pool, &session.token, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.account, created);
        assert_eq!(found.expires_at, session.expires_at);
        assert!(
            find_session(&pool, "not-a-token", None)
                .await
                .unwrap()
                .is_none()
        );

        expire(&pool, &session.token).await;
        assert!(
            find_session(&pool, &session.token, None)
                .await
                .unwrap()
                .is_none()
        );
    })
    .await;
}

#[tokio::test]
async fn refuses_a_session_older_than_the_maximum_age_whatever_its_stored_expiry() {
    with_migrated_pool(|pool, _| async move {
        let created = upsert_account_from_oidc(&pool, &ada()).await.unwrap();
        // A session from before a shorter lifetime: created 2 hours ago, expiring in 5 days.
        let token = create_session(&pool, created.id, 3600).await.unwrap().token;
        shift(&pool, &token, "-2 hours", "5 days").await;

        assert!(
            find_session(&pool, &token, Some(3600))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            find_session(&pool, &token, Some(3 * 3600))
                .await
                .unwrap()
                .is_some()
        );
        // Without a maximum age, only the stored expiry counts.
        assert!(find_session(&pool, &token, None).await.unwrap().is_some());
    })
    .await;
}

#[tokio::test]
async fn refuses_a_lifetime_out_of_range() {
    // -1, 0.5, NaN and infinity of the TS cases cannot be a u32.
    for lifetime in [0, 1 << 31, u32::MAX] {
        with_migrated_pool(move |pool, _| async move {
            let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
            let refused = create_session(&pool, id, lifetime).await;
            assert!(
                matches!(refused, Err(SessionError::InvalidLifetime)),
                "lifetime {lifetime} was accepted"
            );
            assert_eq!(count(&pool, "session").await, 0);
        })
        .await;
    }
}

#[tokio::test]
async fn accepts_the_longest_lifetime() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        let longest = u32::try_from(i32::MAX).unwrap();
        assert!(create_session(&pool, id, longest).await.is_ok());
    })
    .await;
}

async fn insert_session_error(pool: &PgPool, token_hash: &str, expires_at: &str) -> String {
    let id = upsert_account_from_oidc(pool, &ada()).await.unwrap().id;
    let error = sqlx::query(
        "insert into core.session (token_hash, account_id, expires_at)
         values ($1, $2, $3::timestamptz)",
    )
    .bind(token_hash)
    .bind(id)
    .bind(expires_at)
    .execute(pool)
    .await
    .unwrap_err();
    error
        .as_database_error()
        .unwrap()
        .constraint()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn enforces_a_positive_lifetime_in_the_database_too() {
    with_migrated_pool(|pool, _| async move {
        let constraint = insert_session_error(&pool, &sha256_hex("t"), "1970-01-01").await;
        assert_eq!(constraint, "session_expires_after_created");
    })
    .await;
}

#[tokio::test]
async fn refuses_to_store_anything_but_a_sha256_hex_digest_as_the_token_hash() {
    with_migrated_pool(|pool, _| async move {
        let constraint = insert_session_error(&pool, "raw-token", "2999-01-01").await;
        assert_eq!(constraint, "session_token_hash_format");
    })
    .await;
}

#[tokio::test]
async fn deletes_a_session_at_logout() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        let kept = create_session(&pool, id, 3600).await.unwrap();
        let token = create_session(&pool, id, 3600).await.unwrap().token;

        assert!(delete_session(&pool, &token).await.unwrap());
        assert!(find_session(&pool, &token, None).await.unwrap().is_none());
        assert!(!delete_session(&pool, &token).await.unwrap());
        assert!(
            find_session(&pool, &kept.token, None)
                .await
                .unwrap()
                .is_some()
        );
    })
    .await;
}

#[tokio::test]
async fn deletes_every_session_of_one_account_and_only_that_account() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        let other = upsert_account_from_oidc(&pool, &bo()).await.unwrap();
        let laptop = create_session(&pool, id, 3600).await.unwrap();
        let phone = create_session(&pool, id, 3600).await.unwrap();
        let kept = create_session(&pool, other.id, 3600).await.unwrap();

        assert_eq!(delete_account_sessions(&pool, id).await.unwrap(), 2);
        assert!(
            find_session(&pool, &laptop.token, None)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            find_session(&pool, &phone.token, None)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            find_session(&pool, &kept.token, None)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(delete_account_sessions(&pool, id).await.unwrap(), 0);
    })
    .await;
}

#[tokio::test]
async fn deletes_only_expired_sessions() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        let live = create_session(&pool, id, 3600).await.unwrap();
        let old = create_session(&pool, id, 3600).await.unwrap();
        expire(&pool, &old.token).await;

        assert_eq!(delete_expired_sessions(&pool, None).await.unwrap(), 1);
        assert_eq!(count(&pool, "session").await, 1);
        assert!(
            find_session(&pool, &live.token, None)
                .await
                .unwrap()
                .is_some()
        );
    })
    .await;
}

#[tokio::test]
async fn with_a_maximum_age_also_deletes_the_sessions_older_than_it() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        let live = create_session(&pool, id, 3600).await.unwrap();
        let old = create_session(&pool, id, 3600).await.unwrap();
        shift(&pool, &old.token, "-2 hours", "5 days").await;

        assert_eq!(delete_expired_sessions(&pool, None).await.unwrap(), 0);
        assert_eq!(delete_expired_sessions(&pool, Some(3600)).await.unwrap(), 1);
        assert_eq!(count(&pool, "session").await, 1);
        assert!(
            find_session(&pool, &live.token, None)
                .await
                .unwrap()
                .is_some()
        );
    })
    .await;
}

#[tokio::test]
async fn dies_with_its_account() {
    with_migrated_pool(|pool, _| async move {
        let id = upsert_account_from_oidc(&pool, &ada()).await.unwrap().id;
        create_session(&pool, id, 3600).await.unwrap();
        sqlx::query("delete from core.account where id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(count(&pool, "session").await, 0);
    })
    .await;
}
