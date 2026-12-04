//! The module contract's purpose binding against Nest's, byte for byte (R5 decision 4): what
//! Nest's `buildCoreContract` (`apps/api/src/modules/core-contract.ts`, run through tsx) seals
//! opens through the Rust `CoreContract` of the same module, and the other way round. Keys come
//! from the R0 vectors (`packages/crypto/vectors/crypto-v3.json`). Needs `pnpm install`.

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

#[path = "../../bosco-contract/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use bosco_contract::{
    ContractError, KeyError, ManagerContext, ModuleManifest, ModuleRight, ModuleServices,
    OneOnOneNote, PersonId, RightsService,
};
use bosco_core::{MasterKey, manager_keys as keys_service};
use bosco_db::accounts::CoreGrant;
use common::fixture::sign_in;
use common::with_migrated_pool;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

static CONTRACT_TEST: ModuleManifest = ModuleManifest {
    name: "contract-test",
    version: "0.0.0",
    rights: &[ModuleRight::Crypto],
    migrations: bosco_contract::ModuleMigrations::NONE,
    events: &[],
    jobs: &[],
    purge: false,
};

static OTHER_MODULE: ModuleManifest = ModuleManifest {
    name: "other-module",
    ..CONTRACT_TEST
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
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

/// The `opens-utf8-note` vector's owner and wrapped key, and master key A (hex).
fn vector_keys() -> (String, Vec<u8>, String) {
    let path = repo_root().join("packages/crypto/vectors/crypto-v3.json");
    let vectors: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let named = |group: &str, name: &str| -> Value {
        vectors[group]
            .as_array()
            .unwrap()
            .iter()
            .find(|vector| vector["name"] == name)
            .unwrap()
            .clone()
    };
    let note = named("decrypt", "opens-utf8-note");
    let key_a = named("masterKeyFingerprints", "master-key-a");
    (
        note["ownerId"].as_str().unwrap().to_owned(),
        hex(note["wrappedKey"].as_str().unwrap()),
        key_a["masterKey"].as_str().unwrap().to_owned(),
    )
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// Runs a tsx script with `args`; returns its trimmed stdout.
fn run_tsx(script: &str, args: &[&str]) -> String {
    let path = std::env::temp_dir().join(format!(
        "bosco-module-contract-{}-{}.mts",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, script).unwrap();
    let output = Command::new("pnpm")
        .args(["--filter", "@bosco/db", "exec", "tsx"])
        .arg(&path)
        .args(args)
        .current_dir(repo_root())
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(
        output.status.success(),
        "tsx failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// What Nest's core contract of `contract-test` seals with purpose `note:1`: a plain
/// `encrypt`, and a 1:1 field under `oneOnOnePurpose` (what `oneOnOne.encrypt` binds).
fn seal_in_nest(wrapped_key: &[u8], master_key: &str, owner: &str, person: &str) -> [Vec<u8>; 2] {
    let crypto = repo_root().join("packages/crypto/src/index.ts");
    let contract = repo_root().join("apps/api/src/modules/core-contract.ts");
    let packages = repo_root().join("packages");
    // The workspace packages resolve to their sources: the Rust CI job does not build them.
    let script = format!(
        "import {{ registerHooks }} from 'node:module';\n\
         import {{ pathToFileURL }} from 'node:url';\n\
         registerHooks({{ resolve(specifier, context, next) {{\n\
           const name = /^@bosco\\/(crypto|db|module-sdk)$/.exec(specifier)?.[1];\n\
           if (name === undefined) return next(specifier, context);\n\
           return next(pathToFileURL({packages:?} + '/' + name + '/src/index.ts').href, context);\n\
         }} }});\n\
         const {{ encrypt }} = await import({crypto:?});\n\
         const {{ buildCoreContract, oneOnOnePurpose }} = await import({contract:?});\n\
         const [wk, mk, owner, person] = process.argv.slice(2);\n\
         const bytes = (s) => Uint8Array.from(Buffer.from(s, 'hex'));\n\
         const seal = (ownerId, text, purpose) =>\n\
           encrypt(text, bytes(wk), bytes(mk), {{ ownerId, purpose }});\n\
         const keys = {{ encryptFor: seal, decryptFor: () => {{ throw new Error('unused'); }} }};\n\
         const core = buildCoreContract({{\n\
           module: {{ name: 'contract-test', rights: ['crypto'] }},\n\
           db: null, keys, jobs: null, rights: null, managerId: () => owner, currency: 'EUR',\n\
         }});\n\
         const plain = await core.encrypt('plain note', 'note:1');\n\
         const purpose = oneOnOnePurpose('contract-test', person, 'note:1');\n\
         const note = await seal(owner, '1:1 note', purpose);\n\
         const hex = (b) => Buffer.from(b).toString('hex');\n\
         process.stdout.write(hex(plain) + ' ' + hex(note));\n"
    );
    let out = run_tsx(&script, &[&to_hex(wrapped_key), master_key, owner, person]);
    let (plain, note) = out.split_once(' ').unwrap();
    [hex(plain), hex(note)]
}

fn open_in_typescript(
    ciphertext: &[u8],
    wrapped_key: &[u8],
    master_key: &str,
    owner: &str,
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
    let (ciphertext, wrapped_key) = (to_hex(ciphertext), to_hex(wrapped_key));
    let args = [
        ciphertext.as_str(),
        &wrapped_key,
        master_key,
        owner,
        purpose,
    ];
    hex(&run_tsx(&script, &args))
}

/// A signed-in manager whose person has the vector owner's id, holding the vector's key.
async fn vector_owner(pool: &PgPool, owner: &str, wrapped_key: &[u8]) -> ManagerContext {
    sqlx::query("insert into core.person (id, display_name, email) values ($1, $2, $3)")
        .bind(Uuid::parse_str(owner).unwrap())
        .bind("vector-owner")
        .bind("vector-owner@example.test")
        .execute(pool)
        .await
        .unwrap();
    let (_, signed_in) = sign_in(pool, "vector-owner").await;
    let manager = RightsService::new(pool.clone(), false)
        .manager_for_session(&signed_in.token)
        .await
        .unwrap();
    sqlx::query("insert into core.manager_key (manager_person_id, wrapped_key) values ($1, $2)")
        .bind(manager.person_id().0)
        .bind(wrapped_key)
        .execute(pool)
        .await
        .unwrap();
    manager
}

#[tokio::test]
async fn the_module_contract_binds_purposes_byte_for_byte_with_nest() {
    with_migrated_pool(|pool| async move {
        let (owner, wrapped_key, key_a) = vector_keys();
        let manager = vector_owner(&pool, &owner, &wrapped_key).await;
        let person = Uuid::from_u128(0x5eed_0001);
        sqlx::query(
            "insert into core.person (id, display_name, email) values ($1, 'S', 's@x.test')",
        )
        .bind(person)
        .execute(&pool)
        .await
        .unwrap();
        let [plain, one_on_one] = seal_in_nest(&wrapped_key, &key_a, &owner, &person.to_string());

        let master_key = MasterKey::from_bytes(&hex(&key_a)).unwrap();
        let keys = Arc::new(keys_service(pool.clone(), Some(master_key)));
        let rights = RightsService::new(pool.clone(), false);
        let services = Arc::new(ModuleServices::new(
            pool.clone(),
            keys.clone(),
            rights,
            "EUR".into(),
        ));
        let core = services.contract(&CONTRACT_TEST, manager.clone());

        // Nest to Rust: both open through the Rust contract of the same module.
        let opened = core.decrypt(&plain, "note:1").await.unwrap();
        assert_eq!(opened.expose_secret(), b"plain note", "Nest's encrypt");
        let stored = OneOnOneNote {
            person: PersonId(person),
            author: manager.person_id(),
            ciphertext: one_on_one.clone(),
            purpose: "note:1".to_owned(),
        };
        let opened = core.one_on_one_decrypt(&stored).await.unwrap().unwrap();
        assert_eq!(
            opened.expose_secret(),
            b"1:1 note",
            "Nest's oneOnOnePurpose"
        );

        // Bound to the module: neither another module nor the raw purpose opens it.
        let other = services.contract(&OTHER_MODULE, manager.clone());
        let refused = other.decrypt(&plain, "note:1").await;
        assert!(
            matches!(refused, Err(ContractError::NotDecryptable)),
            "other module"
        );
        let raw = keys
            .decrypt_for(&manager, &plain, "note:1", CoreGrant::issue())
            .await;
        assert!(matches!(raw, Err(KeyError::Crypto(_))), "raw purpose");
        // The plain calls cannot name a 1:1 purpose.
        let reserved = core.decrypt(&one_on_one, "one-on-one:x").await;
        assert!(
            matches!(reserved, Err(ContractError::PurposeReserved)),
            "reserved prefix"
        );

        // Rust to Nest: what the Rust contract seals opens under Nest's bound purpose.
        let sealed = core.encrypt(b"made in rust", "note:2").await.unwrap();
        let purpose = "module:contract-test:note:2";
        let opened = open_in_typescript(&sealed, &wrapped_key, &key_a, &owner, purpose);
        assert_eq!(opened, b"made in rust", "Rust contract in TS");

        // Each read audited as Nest audits it; the refused ones left nothing.
        let audited: Vec<(String, String, Option<Uuid>)> = sqlx::query_as(
            "select module, purpose, subject_person_id from core.audit_log
             where action = 'decrypt' order by subject_person_id nulls first",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let note_purpose = format!("one-on-one:author:{owner}:note:1");
        let expected = [
            ("contract-test".to_owned(), "note:1".to_owned(), None),
            ("contract-test".to_owned(), note_purpose, Some(person)),
        ];
        assert_eq!(audited, expected, "audit entries");
    })
    .await;
}
