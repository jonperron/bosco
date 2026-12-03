//! Manager keys and the master key state, case for case with
//! `packages/db/test/manager-keys.integration.test.ts`. The TypeScript suite shares one database
//! across its cases; here each case gets its own and sets up the state it relied on.
// The helpers below are test code too; clippy.toml's in-tests allowance only covers `#[test]`s.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use bosco_db::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_db::manager_keys::{
    ManagerKeyError, StoredManagerKey, begin_manager_key_transaction, find_manager_key,
    find_master_key_fingerprint, finish_master_key_rotation, insert_manager_key,
    list_manager_keys_after, replace_wrapped_key, switch_master_key,
};
use common::with_migrated_pool;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// Fictitious records on the reserved example.com domain (RFC 2606).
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

fn bytes(seed: u8) -> Vec<u8> {
    (0..8).map(|index| seed + index).collect()
}

fn key(seed: u8) -> StoredManagerKey {
    StoredManagerKey {
        wrapped_key: bytes(seed),
    }
}

// Stand-ins for bosco-crypto master key fingerprints: the database only compares bytes.
fn fingerprint() -> Vec<u8> {
    bytes(200)
}

fn other_fingerprint() -> Vec<u8> {
    bytes(100)
}

async fn stored_fingerprint(pool: &PgPool) -> Option<Vec<u8>> {
    find_master_key_fingerprint(pool).await.unwrap()
}

async fn stored_key(pool: &PgPool, owner: Uuid) -> Option<Vec<u8>> {
    find_manager_key(pool, owner)
        .await
        .unwrap()
        .map(|key| key.wrapped_key)
}

/// The state the TypeScript suite's later cases inherit: under `fingerprint()`, not rotating.
async fn under_fingerprint(pool: &PgPool) {
    switch_master_key(pool, &other_fingerprint(), &fingerprint())
        .await
        .unwrap();
    finish_master_key_rotation(pool, &fingerprint())
        .await
        .unwrap();
}

/// Begins a transaction on a separate connection holding `statement`'s row locks until it ends.
async fn hold(url: &str, statement: &'static str) -> PgConnection {
    let mut holder = PgConnection::connect(url).await.unwrap();
    sqlx::query("begin").execute(&mut holder).await.unwrap();
    sqlx::query(statement).execute(&mut holder).await.unwrap();
    holder
}

async fn roll_back(mut holder: PgConnection) {
    sqlx::query("rollback").execute(&mut holder).await.unwrap();
    holder.close().await.unwrap();
}

// manager keys

#[tokio::test]
async fn stores_the_key_bytes_and_reads_them_back_none_before() {
    with_migrated_pool(|pool, _| async move {
        let owner = manager(&pool, "key-owner").await;
        assert_eq!(stored_key(&pool, owner).await, None);
        let inserted = insert_manager_key(&pool, owner, &key(1), &fingerprint()).await;
        assert!(inserted.unwrap());
        assert_eq!(stored_key(&pool, owner).await, Some(bytes(1)));
    })
    .await;
}

#[tokio::test]
async fn keeps_only_the_wrapped_key_the_recovery_key_column_is_gone() {
    with_migrated_pool(|pool, _| async move {
        let columns: Vec<String> = sqlx::query_scalar(
            "select column_name::text from information_schema.columns
             where table_schema = 'core' and table_name = 'manager_key' order by column_name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            columns,
            [
                "created_at",
                "manager_person_id",
                "updated_at",
                "wrapped_key"
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn keeps_the_first_key_when_concurrent_inserts_race_one_current_key_per_manager() {
    with_migrated_pool(|pool, _| async move {
        let owner = manager(&pool, "key-race").await;
        let racers = (0..8u8).map(|seed| {
            let pool = pool.clone();
            tokio::spawn(async move {
                insert_manager_key(&pool, owner, &key(seed), &fingerprint())
                    .await
                    .unwrap()
            })
        });
        let mut results = Vec::new();
        for racer in racers.collect::<Vec<_>>() {
            results.push(racer.await.unwrap());
        }
        assert_eq!(results.iter().filter(|won| **won).count(), 1, "{results:?}");
        let winner = results.iter().position(|won| *won).unwrap();
        let winner = u8::try_from(winner).unwrap();
        assert_eq!(stored_key(&pool, owner).await, Some(bytes(winner)));
    })
    .await;
}

#[tokio::test]
async fn refuses_at_the_database_a_second_row_for_the_same_manager() {
    with_migrated_pool(|pool, _| async move {
        let owner = manager(&pool, "key-unique").await;
        let insert = || {
            sqlx::query(
                "insert into core.manager_key (manager_person_id, wrapped_key) values ($1, $2)",
            )
            .bind(owner)
            .bind(bytes(1))
            .execute(&pool)
        };
        insert().await.unwrap();
        let error = insert().await.unwrap_err();
        let code = error.as_database_error().and_then(|db| db.code());
        assert_eq!(code.as_deref(), Some("23505"), "{error:?}");
    })
    .await;
}

#[tokio::test]
async fn refuses_a_key_for_no_person() {
    with_migrated_pool(|pool, _| async move {
        let nobody = Uuid::parse_str("00000000-0000-4000-8000-000000000000").unwrap();
        let error = insert_manager_key(&pool, nobody, &key(1), &fingerprint())
            .await
            .unwrap_err();
        let ManagerKeyError::Query(driver) = &error else {
            panic!("expected a query error, got {error:?}");
        };
        assert_eq!(driver.code().as_deref(), Some("23503"), "{error:?}");
    })
    .await;
}

// master key state

#[tokio::test]
async fn records_the_first_fingerprint_then_refuses_a_writer_under_another_master_key() {
    with_migrated_pool(|pool, _| async move {
        let first = manager(&pool, "fingerprint-first").await;
        insert_manager_key(&pool, first, &key(1), &fingerprint())
            .await
            .unwrap();
        assert_eq!(stored_fingerprint(&pool).await, Some(fingerprint()));

        let stale = manager(&pool, "fingerprint-stale").await;
        let error = insert_manager_key(&pool, stale, &key(2), &other_fingerprint())
            .await
            .unwrap_err();
        assert!(
            matches!(error, ManagerKeyError::MasterKeyMismatch),
            "{error:?}"
        );
        assert_eq!(error.code(), Some("master_key_mismatch"));
        assert_eq!(stored_key(&pool, stale).await, None);
    })
    .await;
}

#[tokio::test]
async fn switches_from_the_old_fingerprint_resumes_a_switch_refuses_an_unknown_one() {
    with_migrated_pool(|pool, _| async move {
        assert_eq!(stored_fingerprint(&pool).await, None);
        switch_master_key(&pool, &other_fingerprint(), &fingerprint())
            .await
            .unwrap();
        assert_eq!(stored_fingerprint(&pool).await, Some(fingerprint()));

        switch_master_key(&pool, &fingerprint(), &other_fingerprint())
            .await
            .unwrap();
        assert_eq!(stored_fingerprint(&pool).await, Some(other_fingerprint()));
        switch_master_key(&pool, &fingerprint(), &other_fingerprint())
            .await
            .unwrap();
        assert_eq!(stored_fingerprint(&pool).await, Some(other_fingerprint()));

        let error = switch_master_key(&pool, &bytes(7), &bytes(9))
            .await
            .unwrap_err();
        assert!(
            matches!(error, ManagerKeyError::MasterKeyMismatch),
            "{error:?}"
        );
        assert_eq!(stored_fingerprint(&pool).await, Some(other_fingerprint()));
        switch_master_key(&pool, &other_fingerprint(), &fingerprint())
            .await
            .unwrap();
        finish_master_key_rotation(&pool, &fingerprint())
            .await
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn refuses_key_creation_from_the_switch_until_the_rotation_finishes() {
    with_migrated_pool(|pool, _| async move {
        under_fingerprint(&pool).await;
        let owner = manager(&pool, "key-mid-rotation").await;
        switch_master_key(&pool, &fingerprint(), &other_fingerprint())
            .await
            .unwrap();
        let error = insert_manager_key(&pool, owner, &key(1), &other_fingerprint())
            .await
            .unwrap_err();
        assert!(matches!(error, ManagerKeyError::MasterKeyBusy), "{error:?}");
        assert_eq!(error.code(), Some("master_key_busy"));
        // Finishing under the old fingerprint changes nothing.
        finish_master_key_rotation(&pool, &fingerprint())
            .await
            .unwrap();
        let error = insert_manager_key(&pool, owner, &key(1), &other_fingerprint())
            .await
            .unwrap_err();
        assert!(matches!(error, ManagerKeyError::MasterKeyBusy), "{error:?}");
        finish_master_key_rotation(&pool, &other_fingerprint())
            .await
            .unwrap();
        let inserted = insert_manager_key(&pool, owner, &key(1), &other_fingerprint()).await;
        assert!(inserted.unwrap());
    })
    .await;
}

#[tokio::test]
async fn pages_through_the_keys_in_manager_order() {
    with_migrated_pool(|pool, _| async move {
        for (seed, name) in [(1, "page-a"), (2, "page-b"), (3, "page-c")] {
            let owner = manager(&pool, name).await;
            insert_manager_key(&pool, owner, &key(seed), &fingerprint())
                .await
                .unwrap();
        }
        let all = list_manager_keys_after(&pool, None, 1000).await.unwrap();
        let ids: Vec<Uuid> = all.iter().map(|row| row.manager_person_id).collect();
        assert_eq!(ids.len(), 3);
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
        // Uuid order is byte order, the order of their lowercase text (as the TS suite sorts).
        let mut texts: Vec<String> = ids.iter().map(Uuid::to_string).collect();
        texts.sort();
        assert_eq!(texts, ids.iter().map(Uuid::to_string).collect::<Vec<_>>());

        let first_page = list_manager_keys_after(&pool, None, 1).await.unwrap();
        let second_page = list_manager_keys_after(&pool, Some(ids[0]), 1)
            .await
            .unwrap();
        let page_ids = |page: &[bosco_db::manager_keys::WrappedManagerKey]| {
            page.iter()
                .map(|row| row.manager_person_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(page_ids(&first_page), &ids[0..1]);
        assert_eq!(page_ids(&second_page), &ids[1..2]);
        let found = stored_key(&pool, ids[0]).await;
        assert_eq!(Some(first_page[0].wrapped_key.clone()), found);
    })
    .await;
}

#[tokio::test]
async fn replaces_a_wrapped_key_only_while_it_holds_the_bytes_read_compare_and_swap() {
    with_migrated_pool(|pool, _| async move {
        let owner = manager(&pool, "key-cas").await;
        insert_manager_key(&pool, owner, &key(1), &fingerprint())
            .await
            .unwrap();

        let replace = |expected: u8, wrapped: u8| {
            let pool = pool.clone();
            async move {
                replace_wrapped_key(&pool, owner, &bytes(expected), &bytes(wrapped))
                    .await
                    .unwrap()
            }
        };
        assert!(!replace(3, 4).await);
        assert!(replace(1, 2).await);
        assert!(!replace(1, 5).await);
        assert_eq!(stored_key(&pool, owner).await, Some(bytes(2)));
    })
    .await;
}

#[tokio::test]
async fn gives_up_after_a_bounded_wait_while_a_rotation_holds_the_state_row() {
    with_migrated_pool(|pool, url| async move {
        under_fingerprint(&pool).await;
        let owner = manager(&pool, "key-busy").await;
        let rotation = hold(&url, "select * from core.master_key_state for update").await;
        let outcome = insert_manager_key(&pool, owner, &key(1), &fingerprint()).await;
        roll_back(rotation).await;
        let error = outcome.unwrap_err();
        assert!(matches!(error, ManagerKeyError::MasterKeyBusy), "{error:?}");
        assert_eq!(stored_key(&pool, owner).await, None);
    })
    .await;
}

// Rust-only cases: the rotation batch transaction the TS suite reaches through the API.

#[tokio::test]
async fn a_rotation_batch_reads_and_swaps_in_one_bounded_transaction() {
    with_migrated_pool(|pool, url| async move {
        let owner = manager(&pool, "key-batch").await;
        insert_manager_key(&pool, owner, &key(1), &fingerprint())
            .await
            .unwrap();

        let mut batch = begin_manager_key_transaction(&pool).await.unwrap();
        let rows = list_manager_keys_after(&mut *batch, None, 10)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        let swapped = replace_wrapped_key(&mut *batch, owner, &rows[0].wrapped_key, &bytes(9))
            .await
            .unwrap();
        assert!(swapped);
        batch.commit().await.unwrap();
        assert_eq!(stored_key(&pool, owner).await, Some(bytes(9)));

        // Another writer holds the key row: the batch fails after the bound instead of waiting.
        let writer = hold(&url, "select * from core.manager_key for update").await;
        let mut batch = begin_manager_key_transaction(&pool).await.unwrap();
        let outcome = replace_wrapped_key(&mut *batch, owner, &bytes(9), &bytes(4)).await;
        drop(batch);
        roll_back(writer).await;
        let error = outcome.unwrap_err();
        assert!(matches!(error, ManagerKeyError::MasterKeyBusy), "{error:?}");
        assert_eq!(stored_key(&pool, owner).await, Some(bytes(9)));
    })
    .await;
}

#[test]
fn key_bytes_stay_out_of_debug_output() {
    let stored = StoredManagerKey {
        wrapped_key: vec![0xab; 4],
    };
    let printed = format!("{stored:?}");
    assert!(
        !printed.contains("171") && !printed.contains("ab"),
        "{printed}"
    );
    let listed = bosco_db::manager_keys::WrappedManagerKey {
        manager_person_id: Uuid::nil(),
        wrapped_key: vec![0xab; 4],
    };
    let printed = format!("{listed:?}");
    assert!(
        !printed.contains("171") && printed.contains("4 bytes"),
        "{printed}"
    );
}
