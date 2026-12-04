//! Manager keys, the master key startup check and the master key rotation, against the compose
//! Postgres. Cross-implementation: keys and ciphertexts made by `@bosco/crypto` (the R0 vectors,
//! `packages/crypto/vectors/crypto-v3.json`) open through the Rust services, and what the Rust
//! services wrap or encrypt opens in `@bosco/crypto` (run through tsx).

// Helpers outside the test functions abort the test on a failed setup step, as in common/.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

// bosco-contract's support module (it also serves the rights matrix).
#[path = "../../bosco-contract/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use bosco_contract::{KeyError, ManagerContext, ManagerKeyStatus, RightsService};
use bosco_core::{
    MasterKey, MasterKeyRotationError, MasterKeyRotationResult, MasterKeyStartupError,
    load_master_key, manager_keys as keys_service, rotate_master_key,
};
use bosco_db::accounts::CoreGrant;
use bosco_db::manager_keys;
use common::fixture::sign_in;
use common::with_migrated_pool;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// Master key A of the vectors as a key file (`openssl rand -base64 32` format).
const MASTER_KEY_A_FILE: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=\n";

/// A name no other test process or call uses, for temporary files.
fn unique() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos}-{count}", std::process::id())
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn vectors() -> Value {
    let path = repo_root().join("packages/crypto/vectors/crypto-v3.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn vector<'a>(vectors: &'a Value, group: &str, name: &str) -> &'a Value {
    vectors[group]
        .as_array()
        .unwrap()
        .iter()
        .find(|vector| vector["name"] == name)
        .unwrap_or_else(|| panic!("no vector {group}/{name}"))
}

fn field<'a>(vector: &'a Value, name: &str) -> &'a str {
    vector[name].as_str().unwrap()
}

fn master_key_hex(vectors: &Value, name: &str) -> String {
    field(vector(vectors, "masterKeyFingerprints", name), "masterKey").to_owned()
}

fn master_key(vectors: &Value, name: &str) -> MasterKey {
    MasterKey::from_bytes(&hex(&master_key_hex(vectors, name))).unwrap()
}

async fn manager(pool: &PgPool, name: &str) -> ManagerContext {
    let (_, signed_in) = sign_in(pool, name).await;
    RightsService::new(pool.clone(), false)
        .manager_for_session(&signed_in.token)
        .await
        .unwrap()
}

/// A manager whose person has the given id, so a vector made for that owner opens for them.
async fn manager_with_id(pool: &PgPool, id: &str, name: &str) -> ManagerContext {
    sqlx::query("insert into core.person (id, display_name, email) values ($1, $2, $3)")
        .bind(Uuid::parse_str(id).unwrap())
        .bind(name)
        .bind(format!("{name}@example.test"))
        .execute(pool)
        .await
        .unwrap();
    let manager = manager(pool, name).await;
    assert_eq!(
        manager.person_id().0.to_string(),
        id,
        "sign-in links the seeded person"
    );
    manager
}

async fn store_wrapped_key(pool: &PgPool, manager: &ManagerContext, wrapped_key: &[u8]) {
    sqlx::query("insert into core.manager_key (manager_person_id, wrapped_key) values ($1, $2)")
        .bind(manager.person_id().0)
        .bind(wrapped_key)
        .execute(pool)
        .await
        .unwrap();
}

async fn stored_key(pool: &PgPool, manager: &ManagerContext) -> Vec<u8> {
    manager_keys::find_manager_key(pool, manager.person_id().0)
        .await
        .unwrap()
        .unwrap()
        .wrapped_key
}

/// Decrypts with `@bosco/crypto` (the TypeScript source, through tsx); returns the plaintext.
fn decrypt_in_typescript(
    ciphertext: &[u8],
    wrapped_key: &[u8],
    master_key_hex: &str,
    owner_id: &str,
    purpose: &str,
) -> Vec<u8> {
    let crypto = repo_root().join("packages/crypto/src/index.ts");
    let script = format!(
        "import {{ decrypt }} from {crypto:?};\n\
         const [ct, wk, mk, ownerId, purpose] = process.argv.slice(2);\n\
         const bytes = (s) => Uint8Array.from(Buffer.from(s, 'hex'));\n\
         const out = await decrypt(bytes(ct), bytes(wk), bytes(mk), {{ ownerId, purpose }});\n\
         process.stdout.write(Buffer.from(out).toString('hex'));\n"
    );
    let path = std::env::temp_dir().join(format!("bosco-open-{}.mts", unique()));
    std::fs::write(&path, script).unwrap();
    let output = Command::new("pnpm")
        .args(["--filter", "@bosco/db", "exec", "tsx"])
        .arg(&path)
        .args([
            &to_hex(ciphertext),
            &to_hex(wrapped_key),
            master_key_hex,
            owner_id,
            purpose,
        ])
        .current_dir(repo_root())
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        output.status.success(),
        "@bosco/crypto decrypt failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    hex(String::from_utf8(output.stdout).unwrap().trim())
}

#[tokio::test]
async fn startup_accepts_no_file_no_state_and_the_current_key_only() {
    with_migrated_pool(|pool| async move {
        let vectors = vectors();
        let dir = std::env::temp_dir().join(format!("bosco-keys-{}", unique()));
        std::fs::create_dir_all(&dir).unwrap();
        let file_a = dir.join("a.key");
        std::fs::write(&file_a, MASTER_KEY_A_FILE).unwrap();
        let load = |path: PathBuf| {
            let pool = pool.clone();
            async move { load_master_key(&pool, Some(path.as_os_str())).await }
        };

        assert!(
            load_master_key(&pool, None).await.unwrap().is_none(),
            "no file: no key"
        );
        let missing = load(dir.join("missing")).await;
        assert!(
            matches!(missing, Err(MasterKeyStartupError::File(_))),
            "unreadable file"
        );
        assert!(
            load(file_a.clone()).await.unwrap().is_some(),
            "no state accepts any key"
        );

        // The first key creation, under B, records B's fingerprint: A is refused from then on.
        let keys = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-b")));
        keys.create(&manager(&pool, "first").await).await.unwrap();
        let refused = load(file_a.clone()).await;
        assert!(
            matches!(refused, Err(MasterKeyStartupError::Mismatch)),
            "rotated away"
        );

        // Rotated to A, the database is under A: the A file starts again.
        let (b, a) = (
            master_key(&vectors, "master-key-b"),
            master_key(&vectors, "master-key-a"),
        );
        rotate_master_key(&pool, &b, &a, 100).await.unwrap();
        assert!(
            load(file_a).await.unwrap().is_some(),
            "the current key starts"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    })
    .await;
}

#[tokio::test]
async fn create_status_and_encryption_follow_the_nest_rules() {
    with_migrated_pool(|pool| async move {
        let vectors = vectors();
        let alice = manager(&pool, "alice").await;
        let bob = manager(&pool, "bob").await;

        let unconfigured = keys_service(pool.clone(), None);
        let status = unconfigured.status(&alice).await.unwrap();
        let expected = ManagerKeyStatus {
            has_key: false,
            encryption_available: false,
        };
        assert_eq!(status, expected, "no master key: nothing available");
        assert!(matches!(
            unconfigured.create(&alice).await,
            Err(KeyError::NoMasterKey)
        ));
        let no_key = unconfigured
            .encrypt_for(&alice, b"x", "note:1", CoreGrant::issue())
            .await;
        assert!(
            matches!(no_key, Err(KeyError::NoMasterKey)),
            "master key checked first"
        );

        let keys = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-a")));
        let missing = keys
            .encrypt_for(&alice, b"x", "note:1", CoreGrant::issue())
            .await;
        assert!(matches!(missing, Err(KeyError::NoManagerKey)), "no key yet");
        keys.create(&alice).await.unwrap();
        let expected = ManagerKeyStatus {
            has_key: true,
            encryption_available: true,
        };
        assert_eq!(keys.status(&alice).await.unwrap(), expected);
        assert!(
            matches!(keys.create(&alice).await, Err(KeyError::KeyExists)),
            "one key"
        );

        let ciphertext = keys
            .encrypt_for(&alice, b"a note", "note:1", CoreGrant::issue())
            .await
            .unwrap();
        let plaintext = keys
            .decrypt_for(&alice, &ciphertext, "note:1", CoreGrant::issue())
            .await
            .unwrap();
        assert_eq!(plaintext.expose_secret(), b"a note");
        let other_purpose = keys
            .decrypt_for(&alice, &ciphertext, "note:2", CoreGrant::issue())
            .await;
        assert!(
            matches!(other_purpose, Err(KeyError::Crypto(_))),
            "purpose is bound"
        );
        keys.create(&bob).await.unwrap();
        let other_owner = keys
            .decrypt_for(&bob, &ciphertext, "note:1", CoreGrant::issue())
            .await;
        assert!(
            matches!(other_owner, Err(KeyError::Crypto(_))),
            "owner is bound"
        );
    })
    .await;
}

#[tokio::test]
async fn concurrent_first_creations_keep_one_key() {
    with_migrated_pool(|pool| async move {
        let vectors = vectors();
        let alice = manager(&pool, "alice").await;
        let keys = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-a")));
        let (first, second) = tokio::join!(keys.create(&alice), keys.create(&alice));
        let outcomes = [first, second];
        let created = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
        let refused = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Err(KeyError::KeyExists)))
            .count();
        assert_eq!(
            (created, refused),
            (1, 1),
            "one wins, the other gets KEY_EXISTS"
        );
    })
    .await;
}

#[tokio::test]
async fn creation_waits_for_a_rotation_and_refuses_a_rotated_key() {
    with_migrated_pool(|pool| async move {
        let vectors = vectors();
        let (a, b) = (
            master_key(&vectors, "master-key-a"),
            master_key(&vectors, "master-key-b"),
        );
        let under_a = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-a")));
        under_a
            .create(&manager(&pool, "alice").await)
            .await
            .unwrap();

        // An interrupted rotation: switched to B, never finished.
        let (fingerprint_a, fingerprint_b) = (a.fingerprint().unwrap(), b.fingerprint().unwrap());
        manager_keys::switch_master_key(&pool, &fingerprint_a, &fingerprint_b)
            .await
            .unwrap();
        let bob = manager(&pool, "bob").await;
        let under_b = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-b")));
        let busy = under_b.create(&bob).await;
        assert!(
            matches!(busy, Err(KeyError::MasterKeyBusy)),
            "rotation not finished"
        );
        let stale = under_a.create(&bob).await;
        assert!(
            matches!(stale, Err(KeyError::MasterKeyMismatch)),
            "old key refused"
        );

        rotate_master_key(&pool, &a, &b, 100).await.unwrap();
        under_b.create(&bob).await.unwrap();
    })
    .await;
}

#[tokio::test]
async fn typescript_keys_open_in_rust_and_rust_keys_open_in_typescript() {
    with_migrated_pool(|pool| async move {
        let vectors = vectors();
        let note = vector(&vectors, "decrypt", "opens-utf8-note");
        let (owner, purpose) = (field(note, "ownerId"), field(note, "purpose"));
        let ts_manager = manager_with_id(&pool, owner, "vector-owner").await;
        store_wrapped_key(&pool, &ts_manager, &hex(field(note, "wrappedKey"))).await;
        let rust_manager = manager(&pool, "rust-owner").await;
        let under_a = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-a")));
        under_a.create(&rust_manager).await.unwrap();

        // TypeScript to Rust: a TS-wrapped key and TS ciphertext open in the Rust service.
        let expected = hex(field(&note["expect"], "plaintext"));
        let ts_ciphertext = hex(field(note, "ciphertext"));
        let opened = under_a
            .decrypt_for(&ts_manager, &ts_ciphertext, purpose, CoreGrant::issue())
            .await
            .unwrap();
        assert_eq!(
            opened.expose_secret(),
            expected.as_slice(),
            "TS vector in Rust"
        );

        // Rust to TypeScript: a Rust-made key and ciphertext open in @bosco/crypto.
        let rust_owner = rust_manager.person_id().0.to_string();
        let rust_ciphertext = under_a
            .encrypt_for(&rust_manager, b"made in rust", "note:1", CoreGrant::issue())
            .await
            .unwrap();
        let key_a = master_key_hex(&vectors, "master-key-a");
        let rust_key = stored_key(&pool, &rust_manager).await;
        let opened =
            decrypt_in_typescript(&rust_ciphertext, &rust_key, &key_a, &rust_owner, "note:1");
        assert_eq!(opened, b"made in rust", "Rust key and ciphertext in TS");

        // Rotated by Rust to B: both keys still open their data, in both implementations.
        let (a, b) = (
            master_key(&vectors, "master-key-a"),
            master_key(&vectors, "master-key-b"),
        );
        let result = rotate_master_key(&pool, &a, &b, 1).await.unwrap();
        let expected_result = MasterKeyRotationResult {
            rewrapped: 2,
            already_current: 0,
        };
        assert_eq!(result, expected_result, "both keys moved, one per batch");
        let under_b = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-b")));
        let opened = under_b
            .decrypt_for(&ts_manager, &ts_ciphertext, purpose, CoreGrant::issue())
            .await
            .unwrap();
        assert_eq!(
            opened.expose_secret(),
            expected.as_slice(),
            "TS data after rotation"
        );
        let key_b = master_key_hex(&vectors, "master-key-b");
        let rewrapped = stored_key(&pool, &ts_manager).await;
        let opened = decrypt_in_typescript(&ts_ciphertext, &rewrapped, &key_b, owner, purpose);
        assert_eq!(opened, expected, "Rust-rewrapped TS key in TS");
    })
    .await;
}

#[tokio::test]
async fn rotation_resumes_and_refuses_wrong_files() {
    with_migrated_pool(|pool| async move {
        let vectors = vectors();
        let (a, b) = (
            master_key(&vectors, "master-key-a"),
            master_key(&vectors, "master-key-b"),
        );
        let empty = rotate_master_key(&pool, &a, &b, 100).await.unwrap();
        assert_eq!(
            (empty.rewrapped, empty.already_current),
            (0, 0),
            "no keys: nothing to do"
        );
        let back = rotate_master_key(&pool, &b, &a, 100).await.unwrap();
        assert_eq!(back.rewrapped, 0, "back to A, still no keys");

        let keys = keys_service(pool.clone(), Some(master_key(&vectors, "master-key-a")));
        for name in ["m1", "m2", "m3"] {
            keys.create(&manager(&pool, name).await).await.unwrap();
        }
        let zero = rotate_master_key(&pool, &a, &b, 0).await;
        assert!(
            matches!(zero, Err(MasterKeyRotationError::ZeroBatchSize)),
            "zero batch"
        );
        let same = rotate_master_key(&pool, &a, &a, 100).await;
        assert!(
            matches!(same, Err(MasterKeyRotationError::SameKey)),
            "same key"
        );
        let wrong = rotate_master_key(&pool, &b, &MasterKey::generate().unwrap(), 100).await;
        assert!(
            matches!(wrong, Err(MasterKeyRotationError::Unopenable { .. })),
            "wrong old file fails before any change"
        );
        assert!(
            load_state_is(&pool, &a).await,
            "state untouched by the refused runs"
        );

        let first = rotate_master_key(&pool, &a, &b, 2).await.unwrap();
        assert_eq!((first.rewrapped, first.already_current), (3, 0));
        let resumed = rotate_master_key(&pool, &a, &b, 2).await.unwrap();
        assert_eq!(
            (resumed.rewrapped, resumed.already_current),
            (0, 3),
            "rerun skips"
        );
        assert!(load_state_is(&pool, &b).await, "the database is under B");
    })
    .await;
}

async fn load_state_is(pool: &PgPool, key: &MasterKey) -> bool {
    let stored = manager_keys::find_master_key_fingerprint(pool)
        .await
        .unwrap();
    stored.as_deref() == Some(key.fingerprint().unwrap().as_slice())
}
