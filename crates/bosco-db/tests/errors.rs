//! The crate's errors never print the driver's detail: a unique violation quotes the email.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use bosco_db::DbError;
use bosco_db::access::AccessError;
use bosco_db::accounts::AccountError;
use bosco_db::people_lock::PeopleLockError;
use bosco_db::sessions::SessionError;
use common::with_migrated_pool;
use sqlx::PgPool;

const EMAIL: &str = "unique-violation@example.com";

/// A unique violation on `core.person`'s email index, from a real query.
async fn email_violation(pool: &PgPool) -> sqlx::Error {
    let insert = "insert into core.person (display_name, email) values ('Someone', $1)";
    sqlx::query(insert).bind(EMAIL).execute(pool).await.unwrap();
    let error = sqlx::query(insert)
        .bind(EMAIL)
        .execute(pool)
        .await
        .unwrap_err();
    assert!(
        format!("{error:?}").contains(EMAIL),
        "the driver detail quotes it: {error:?}"
    );
    error
}

fn assert_hides_email(what: &str, debug: String, display: String) {
    assert!(
        !debug.contains(EMAIL),
        "{what} Debug prints the email: {debug}"
    );
    assert!(
        !display.contains(EMAIL),
        "{what} Display prints the email: {display}"
    );
    assert!(
        debug.contains("23505"),
        "{what} Debug keeps the SQLSTATE: {debug}"
    );
}

#[tokio::test]
async fn errors_hide_the_detail_of_a_unique_violation() {
    with_migrated_pool(|pool, _| async move {
        let error = DbError::from(email_violation(&pool).await);
        assert_hides_email("DbError", format!("{error:?}"), format!("{error}"));
        let error = PeopleLockError::from(email_violation_again(&pool).await);
        assert_hides_email("PeopleLockError", format!("{error:?}"), format!("{error}"));
        let error = SessionError::from(email_violation_again(&pool).await);
        assert_hides_email("SessionError", format!("{error:?}"), format!("{error}"));
        let error = AccountError::from(email_violation_again(&pool).await);
        assert!(matches!(error, AccountError::Query(_)), "{error}");
        assert_hides_email("AccountError", format!("{error:?}"), format!("{error}"));
        // AccessError maps this index to PersonEmailConflict; any other violation stays Query.
        let error = AccessError::from(email_violation_again(&pool).await);
        assert!(matches!(error, AccessError::PersonEmailConflict), "{error}");
    })
    .await;
}

/// The same violation again (the first row is already there).
async fn email_violation_again(pool: &PgPool) -> sqlx::Error {
    sqlx::query("insert into core.person (display_name, email) values ('Someone', $1)")
        .bind(EMAIL)
        .execute(pool)
        .await
        .unwrap_err()
}
