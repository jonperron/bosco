//! The TypeScript demo seed (`pnpm db:seed`, `packages/db/src/seed.ts`) against the order an
//! install really follows: the server migrates at start, then the seed runs. In local mode the
//! start has already created the local account and its person, and the demo must be theirs.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use bosco_db::access::list_managed_persons;
use bosco_db::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_db::teams::list_owned_teams;
use common::{seed_demo_data, try_seed_demo_data, with_migrated_pool};
use sqlx::PgPool;
use uuid::Uuid;

/// What a local-mode start does (`bosco-api` `connect_auth`, `local_manager_identity`).
async fn start_in_local_mode(pool: &PgPool) -> Uuid {
    let identity = OidcIdentity {
        subject: "local".to_owned(),
        email: "manager@localhost".to_owned(),
        display_name: "Local manager".to_owned(),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    account.person_id.expect("the local account links at start")
}

#[tokio::test]
async fn a_seed_after_a_local_mode_start_gives_the_demo_to_the_local_manager() {
    with_migrated_pool(|pool, url| async move {
        let manager = start_in_local_mode(&pool).await;

        seed_demo_data(&url);

        let people = list_managed_persons(&pool, manager).await.unwrap();
        assert_eq!(
            people.len(),
            12,
            "the local manager manages the 12 demo people"
        );
        let teams = list_owned_teams(&pool, manager).await.unwrap();
        assert_eq!(teams.len(), 2, "the local manager owns both demo teams");
        // The next request of the running server finds the same account and person.
        assert_eq!(
            start_in_local_mode(&pool).await,
            manager,
            "the local link is kept"
        );

        seed_demo_data(&url);
        let people = list_managed_persons(&pool, manager).await.unwrap();
        assert_eq!(people.len(), 12, "a rerun inserts nothing");
    })
    .await;
}

#[tokio::test]
async fn the_seed_refuses_a_local_install_that_holds_real_people() {
    with_migrated_pool(|pool, url| async move {
        start_in_local_mode(&pool).await;
        sqlx::query("insert into core.person (display_name, email) values ('Real', 'r@corp.test')")
            .execute(&pool)
            .await
            .unwrap();

        let refused = try_seed_demo_data(&url).expect_err("real people block the seed");
        assert!(
            refused.contains("Refusing to seed"),
            "refusal message: {refused}"
        );
        let people: i64 = sqlx::query_scalar("select count(*) from core.person")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(people, 2, "nothing was seeded");
    })
    .await;
}

/// An account with no person, so only the account guard can refuse the seed.
async fn insert_unlinked_account(pool: &PgPool, subject: &str, email: &str) {
    sqlx::query(
        "insert into core.account (oidc_subject, email, display_name) values ($1, $2, 'A')",
    )
    .bind(subject)
    .bind(email)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_seed_refuses_an_install_where_a_google_manager_signed_in() {
    with_migrated_pool(|pool, url| async move {
        insert_unlinked_account(&pool, "1234567890", "manager@corp.test").await;

        let refused = try_seed_demo_data(&url).expect_err("a real account blocks the seed");
        assert!(
            refused.contains("Refusing to seed"),
            "refusal message: {refused}"
        );
    })
    .await;
}

#[tokio::test]
async fn the_seed_refuses_an_unlinked_local_account() {
    with_migrated_pool(|pool, url| async move {
        insert_unlinked_account(&pool, "local", "manager@localhost").await;

        let refused = try_seed_demo_data(&url).expect_err("an unlinked local account blocks it");
        assert!(
            refused.contains("Refusing to seed"),
            "refusal message: {refused}"
        );
    })
    .await;
}
