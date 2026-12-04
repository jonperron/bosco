//! The module contract end to end, through a test-only module (`contract-probe`, on the fixture
//! module's migrations): its route mounted under `/api/modules/<name>` behind the manager check,
//! its export and erase hooks, its purpose-bound encryption, and its own Postgres role, which
//! cannot read or write a core table. Against the compose Postgres.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco \
//!   cargo test -p bosco-api --test module_contract`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

mod common;

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::extract::{Path, Request};
use axum::http::{Method, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{
    ContractError, CoreContract, Module, ModuleDatabase, ModuleError, ModuleFuture, ModuleManifest,
    ModuleRight, ModuleServices, PersonId, PgPool, RightsService,
};
use bosco_core::MasterKey;
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use common::with_migrated_database;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Row};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "http://localhost:3000";
const MASTER_KEY: [u8; 32] = [7; 32];

static MANIFEST: ModuleManifest = ModuleManifest {
    name: "contract-probe",
    version: "0.0.0",
    rights: &[
        ModuleRight::PeopleRead,
        ModuleRight::Crypto,
        ModuleRight::Jobs,
    ],
    migrations: bosco_contract::ModuleMigrations {
        journal: include_str!("../../../modules/fixture/migrations/meta/_journal.json"),
        files: &[
            (
                "0000_items",
                include_str!("../../../modules/fixture/migrations/0000_items.sql"),
            ),
            (
                "0001_notes",
                include_str!("../../../modules/fixture/migrations/0001_notes.sql"),
            ),
        ],
    },
    events: &[],
    jobs: &["ping"],
    purge: false,
};

/// A module that keeps encrypted notes on people, as a real one would.
struct Probe;

static PROBE: Probe = Probe;

async fn add_note(
    core: CoreContract,
    db: ModuleDatabase,
    Path(id): Path<Uuid>,
    Json(text): Json<String>,
) -> Result<StatusCode, StatusCode> {
    let fail = |_| StatusCode::INTERNAL_SERVER_ERROR;
    let person = PersonId(id);
    if core.find_person(person).await.map_err(fail)?.is_none() {
        return Err(StatusCode::NOT_FOUND);
    }
    let purpose = format!("note:{id}");
    let ciphertext = core
        .encrypt(text.as_bytes(), &purpose)
        .await
        .map_err(fail)?;
    sqlx::query("insert into note (person_id, purpose, ciphertext) values ($1, $2, $3)")
        .bind(id)
        .bind(&purpose)
        .bind(ciphertext)
        .execute(db.pool())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::CREATED)
}

impl Module for Probe {
    fn manifest(&self) -> &'static ModuleManifest {
        &MANIFEST
    }

    fn routes(&self, db: ModuleDatabase) -> Router {
        Router::new()
            .route(
                "/people/{id}/notes",
                post(move |core, path, body| add_note(core, db.clone(), path, body)),
            )
            // A module's own fallback must sit behind the core's checks too.
            .fallback(|| async { StatusCode::NOT_FOUND })
    }

    fn export<'a>(
        &'a self,
        person: PersonId,
        core: &'a CoreContract,
        db: &'a ModuleDatabase,
    ) -> ModuleFuture<'a, Result<Option<Value>, ModuleError>> {
        Box::pin(async move {
            let rows = sqlx::query(
                "select purpose, ciphertext from note where person_id = $1 order by id",
            )
            .bind(person.0)
            .fetch_all(db.pool())
            .await?;
            let mut notes: Vec<String> = Vec::new();
            for row in rows {
                let ciphertext: Vec<u8> = row.get("ciphertext");
                match core.decrypt(&ciphertext, row.get("purpose")).await {
                    Ok(text) => notes.push(String::from_utf8_lossy(text.expose_secret()).into()),
                    // What the manager cannot read is left out entirely.
                    Err(ContractError::NotDecryptable) => {}
                    Err(other) => return Err(other.into()),
                }
            }
            Ok(Some(json!({ "notes": notes })))
        })
    }

    fn erase<'a>(
        &'a self,
        person: PersonId,
        connection: &'a mut PgConnection,
    ) -> ModuleFuture<'a, Result<(), ModuleError>> {
        Box::pin(async move {
            sqlx::query("delete from note where person_id = $1")
                .bind(person.0)
                .execute(connection)
                .await?;
            Ok(())
        })
    }
}

fn auth(pool: &PgPool) -> AuthState {
    AuthState {
        mode: AuthMode::Google {
            public_url: ORIGIN.to_owned(),
        },
        rights: RightsService::new(pool.clone(), false),
        pool: pool.clone(),
        write_limiter: Arc::new(WriteLimiter::default()),
    }
}

fn app(pool: &PgPool, modules: EnabledModules) -> Router {
    build_app(AppOptions {
        version: "0.0.0-test",
        web_dist: None,
        api_docs: false,
        auth: Some(auth(pool)),
        google: None,
        modules,
        currency: "EUR".to_owned(),
        master_key: Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
    })
}

/// A signed-in manager: their session token.
async fn session(pool: &PgPool, subject: &str) -> String {
    let identity = OidcIdentity {
        subject: subject.to_owned(),
        email: format!("{subject}@example.test"),
        display_name: format!("Manager {subject}"),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    create_session(pool, account.id, 3600).await.unwrap().token
}

async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("origin", ORIGIN)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("cookie", format!("__Host-bosco_session={token}"));
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn sqlstate(result: Result<impl Sized, sqlx::Error>) -> String {
    let error = result
        .err()
        .expect("the statement should have been refused");
    error
        .as_database_error()
        .unwrap()
        .code()
        .unwrap()
        .into_owned()
}

#[tokio::test]
async fn a_module_plugs_in_through_the_contract_only() {
    with_migrated_database(|pool, url| async move {
        let registered: [&'static dyn Module; 1] = [&PROBE];
        bosco_core::set_up_modules(&pool, &url, &registered, &registered)
            .await
            .unwrap();
        let names = vec!["contract-probe".to_owned(), "career".to_owned()];
        let enabled = EnabledModules::new(names.clone(), &registered, &registered, &url).unwrap();
        let app = app(&pool, enabled.clone());

        // A manager with a key, managing one person.
        let token = session(&pool, "probe").await;
        let (status, _) = call(
            &app,
            Method::POST,
            "/api/manager-key",
            Some(&token),
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "key created");
        let new_person = json!({"displayName": "Sam", "email": "sam@example.test"});
        let (status, person) =
            call(&app, Method::POST, "/api/people", Some(&token), new_person).await;
        assert_eq!(status, StatusCode::CREATED, "person created");
        let id = person["id"].as_str().unwrap().to_owned();

        // GET /api/modules: every BOSCO_MODULES name, Nest's modules included.
        let (status, listed) =
            call(&app, Method::GET, "/api/modules", Some(&token), Value::Null).await;
        assert_eq!(
            (status, listed),
            (StatusCode::OK, json!({"enabled": names}))
        );
        let (status, _) = call(&app, Method::GET, "/api/modules", None, Value::Null).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "modules list needs a session"
        );

        // The module's route, behind the core's checks, with the request's contract.
        let notes = format!("/api/modules/contract-probe/people/{id}/notes");
        let (status, _) = call(&app, Method::POST, &notes, None, json!("hello")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "no session");
        let (status, _) = call(&app, Method::POST, &notes, Some(&token), json!("hello")).await;
        assert_eq!(status, StatusCode::CREATED, "note added");
        // Express matching: case and a trailing slash do not matter.
        let loose = format!("/API/Modules/contract-probe/people/{id}/notes/");
        let (status, _) = call(&app, Method::POST, &loose, Some(&token), json!("again")).await;
        assert_eq!(status, StatusCode::CREATED, "Express-style path");
        let other = session(&pool, "other").await;
        let (status, _) = call(&app, Method::POST, &notes, Some(&other), json!("x")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "another manager's person");
        let unknown = "/api/modules/contract-probe/nothing";
        let (status, _) = call(&app, Method::GET, unknown, Some(&token), Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "unknown module path");
        let (status, _) = call(&app, Method::GET, unknown, None, Value::Null).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "module fallback needs a session"
        );
        let disabled = self::app(&pool, EnabledModules::names_only(Vec::new()));
        let (status, _) = call(&disabled, Method::POST, &notes, Some(&token), json!("x")).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "a disabled module is not mounted"
        );

        // The export hook, through the contract of the manager exporting.
        let rights = RightsService::new(pool.clone(), false);
        let manager = rights.manager_for_session(&token).await.unwrap();
        let other_manager = rights.manager_for_session(&other).await.unwrap();
        let keys = Arc::new(bosco_core::manager_keys(
            pool.clone(),
            Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        ));
        let services = Arc::new(ModuleServices::new(
            pool.clone(),
            keys,
            rights,
            "EUR".into(),
        ));
        let (_, db) = &enabled.hosted[0];
        let person = PersonId(Uuid::parse_str(&id).unwrap());
        let core = services.contract(&MANIFEST, manager);
        let exported = PROBE.export(person, &core, db).await.unwrap();
        assert_eq!(
            exported,
            Some(json!({"notes": ["hello", "again"]})),
            "export"
        );
        // Another manager's contract cannot open the note: left out, no error.
        let foreign = services.contract(&MANIFEST, other_manager);
        let keyless = PROBE.export(person, &foreign, db).await;
        assert!(
            matches!(
                keyless,
                Err(ModuleError::Contract(ContractError::NoManagerKey))
            ),
            "no key"
        );

        // The contract enforces the manifest: declared jobs only, bounded data.
        let unknown_job = core.enqueue("pong", Map::new()).await;
        assert!(
            matches!(unknown_job, Err(ContractError::UnknownJob { .. })),
            "undeclared job"
        );
        let mut big = Map::new();
        big.insert("blob".into(), Value::String("x".repeat(64 * 1024)));
        let too_large = core.enqueue("ping", big).await;
        assert!(
            matches!(too_large, Err(ContractError::JobDataTooLarge)),
            "64 KiB bound"
        );
        static NO_RIGHTS: ModuleManifest = ModuleManifest {
            rights: &[],
            ..MANIFEST
        };
        let bare = services.contract(&NO_RIGHTS, core_manager(&pool, &token).await);
        assert!(
            matches!(bare.people().await, Err(ContractError::MissingRight { .. })),
            "people:read"
        );
        assert!(
            matches!(
                bare.encrypt(b"x", "n").await,
                Err(ContractError::MissingRight { .. })
            ),
            "crypto"
        );

        // The module's own role: its schema yes, any core table no.
        let module_pool = db.pool();
        let count: i64 = sqlx::query_scalar("select count(*) from note")
            .fetch_one(module_pool)
            .await
            .unwrap();
        assert_eq!(count, 2, "its own table");
        let read = sqlx::query("select * from core.person")
            .fetch_all(module_pool)
            .await;
        assert_eq!(sqlstate(read), "42501", "reading a core table");
        let write = sqlx::query("insert into core.audit_log (action) values ('export')")
            .execute(module_pool)
            .await;
        assert_eq!(sqlstate(write), "42501", "writing a core table");

        // The erase hook, in a transaction as the module's role; idempotent.
        for round in 0..2 {
            let mut tx = module_pool.begin().await.unwrap();
            PROBE.erase(person, &mut tx).await.unwrap();
            tx.commit().await.unwrap();
            let left: i64 = sqlx::query_scalar("select count(*) from note")
                .fetch_one(module_pool)
                .await
                .unwrap();
            assert_eq!(left, 0, "erase round {round}");
        }
        module_pool.close().await;
    })
    .await;
}

async fn core_manager(pool: &PgPool, token: &str) -> bosco_contract::ManagerContext {
    RightsService::new(pool.clone(), false)
        .manager_for_session(token)
        .await
        .unwrap()
}
