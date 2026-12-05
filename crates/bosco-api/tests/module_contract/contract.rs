//! A module plugs in through the contract only: its routes behind the core's checks, its hooks
//! through the contract it is handed, the manifest enforced, and its own Postgres role.

use std::sync::Arc;

use axum::http::{Method, StatusCode};
use bosco_contract::{
    ContractError, Module, ModuleManifest, ModuleServices, PersonId, RightsService,
};
use bosco_core::MasterKey;
use bosco_module_fixture::{FIXTURE, MANIFEST};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::{BASE, MASTER_KEY, call, sqlstate, with_install};

#[tokio::test]
async fn a_module_plugs_in_through_the_contract_only() {
    with_install(|install| async move {
        let app = install.app(true);
        let token = install.current.as_str();
        let (status, _) = call(&app, Method::POST, "/api/manager-key", token, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "key created");
        let id = install.target.as_str();

        // GET /api/modules: every BOSCO_MODULES name.
        let (status, listed) = call(&app, Method::GET, "/api/modules", token, None).await;
        assert_eq!(
            (status, listed),
            (StatusCode::OK, json!({"enabled": ["fixture"]}))
        );
        let (status, _) = call(&app, Method::GET, "/api/modules", "", None).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "modules list needs a session"
        );

        // The module's route, behind the core's checks, with the request's contract.
        let notes = format!("{BASE}/notes/{id}");
        let text = |text: &str| Some(json!({ "text": text }));
        let (status, _) = call(&app, Method::POST, &notes, "", text("hello")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "no session");
        let (status, _) = call(&app, Method::POST, &notes, token, text("hello")).await;
        assert_eq!(status, StatusCode::CREATED, "note added");
        // Express matching: case and a trailing slash do not matter.
        let loose = format!("/API/Modules/fixture/notes/{id}/");
        let (status, _) = call(&app, Method::POST, &loose, token, text("again")).await;
        assert_eq!(status, StatusCode::CREATED, "Express-style path");
        let (status, _) = call(&app, Method::POST, &notes, token, Some(json!({}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no text");
        let other = install.other.as_str();
        let (status, _) = call(&app, Method::POST, &notes, other, text("x")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "another manager's person");
        let unknown = format!("{BASE}/nothing");
        let (status, _) = call(&app, Method::GET, &unknown, token, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "unknown module path");
        let (status, _) = call(&app, Method::GET, &unknown, "", None).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "module fallback needs a session"
        );
        let disabled = install.app(false);
        let (status, _) = call(&disabled, Method::POST, &notes, token, text("x")).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "a disabled module is not mounted"
        );

        // The export hook, through the contract of the manager exporting.
        let rights = RightsService::new(install.pool.clone(), false);
        let manager = rights.manager_for_session(token).await.unwrap();
        let other_manager = rights.manager_for_session(other).await.unwrap();
        let keys = Arc::new(bosco_core::manager_keys(
            install.pool.clone(),
            Some(MasterKey::from_bytes(&MASTER_KEY).unwrap()),
        ));
        let services = Arc::new(ModuleServices::new(
            install.pool.clone(),
            keys,
            rights.clone(),
            "EUR".into(),
        ));
        let (_, db) = &install.enabled().hosted[0];
        let person = PersonId(Uuid::parse_str(id).unwrap());
        let core = services.contract(&MANIFEST, manager);
        assert_public_url(&install.pool, &rights, token).await;
        let exported = FIXTURE.export(person, &core, db).await.unwrap();
        assert_eq!(
            exported,
            Some(json!({"notes": ["hello", "again"]})),
            "export"
        );
        // Another manager's contract (no key) cannot open the notes: left out, no error.
        let foreign = services.contract(&MANIFEST, other_manager);
        let keyless = FIXTURE.export(person, &foreign, db).await.unwrap();
        assert_eq!(keyless, Some(json!({"notes": []})), "no key: left out");

        // The contract enforces the manifest: declared jobs only, bounded data.
        let unknown_job = core.enqueue("pong", Map::new()).await;
        assert!(
            matches!(unknown_job, Err(ContractError::UnknownJob { .. })),
            "undeclared job"
        );
        let mut big = Map::new();
        big.insert("blob".into(), Value::String("x".repeat(64 * 1024)));
        let too_large = core.enqueue("record", big).await;
        assert!(
            matches!(too_large, Err(ContractError::JobDataTooLarge)),
            "64 KiB bound"
        );
        let mut text = Map::new();
        text.insert("outer".into(), json!({ "people": [person.0, "Target"] }));
        assert!(
            matches!(
                core.enqueue("record", text).await,
                Err(ContractError::JobDataNotIds)
            ),
            "no text in job data"
        );
        static NO_RIGHTS: ModuleManifest = ModuleManifest {
            rights: &[],
            ..MANIFEST
        };
        let bare = services.contract(&NO_RIGHTS, rights.manager_for_session(token).await.unwrap());
        assert!(
            matches!(bare.people().await, Err(ContractError::MissingRight { .. })),
            "people:read"
        );
        assert!(
            matches!(
                bare.team_headcount(bosco_contract::TeamId(Uuid::new_v4()))
                    .await,
                Err(ContractError::MissingRight { .. })
            ),
            "team headcount needs people:read"
        );
        assert_eq!(
            core.team_headcount(bosco_contract::TeamId(Uuid::new_v4()))
                .await
                .unwrap(),
            None,
            "a missing team has no headcount"
        );
        assert!(
            matches!(
                bare.encrypt(b"x", "n").await,
                Err(ContractError::MissingRight { .. })
            ),
            "crypto"
        );
        assert!(
            matches!(
                bare.enqueue("record", Map::new()).await,
                Err(ContractError::MissingRight { .. })
            ),
            "jobs"
        );

        // The module's own role: its schema yes, any core table no, even after `reset role`.
        let module_pool = install.module_pool();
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
        let mut connection = module_pool.acquire().await.unwrap();
        sqlx::query("reset role")
            .execute(&mut *connection)
            .await
            .unwrap();
        let read = sqlx::query("select * from core.person")
            .fetch_all(&mut *connection)
            .await;
        assert_eq!(
            sqlstate(read),
            "42501",
            "reading a core table after reset role"
        );
        drop(connection);

        // The erase hook, in a transaction as the module's role; idempotent.
        for round in 0..2 {
            let mut tx = module_pool.begin().await.unwrap();
            FIXTURE.erase(person, &mut tx).await.unwrap();
            tx.commit().await.unwrap();
            let left: i64 = sqlx::query_scalar("select count(*) from note")
                .fetch_one(module_pool)
                .await
                .unwrap();
            assert_eq!(left, 0, "erase round {round}");
        }
    })
    .await;
}

/// `public_url` answers the install's address in both modes, with no right: `PUBLIC_URL` in
/// Google mode, the loopback address the server listens on in local mode.
async fn assert_public_url(pool: &bosco_contract::PgPool, rights: &RightsService, token: &str) {
    static NO_RIGHTS: ModuleManifest = ModuleManifest {
        rights: &[],
        ..MANIFEST
    };
    let google = [
        ("GOOGLE_AUTH_ENABLED", "true"),
        ("GOOGLE_CLIENT_ID", "client-id"),
        ("GOOGLE_CLIENT_SECRET", "client-secret"),
        ("GOOGLE_WORKSPACE_DOMAIN", "example.test"),
        ("PUBLIC_URL", "https://bosco.example.test/"),
    ];
    let local = [("PORT", "4100")];
    let modes: [(&[(&str, &str)], &str); 2] = [
        (&google, "https://bosco.example.test"),
        (&local, "http://127.0.0.1:4100"),
    ];
    for (settings, expected) in modes {
        let mut map: std::collections::HashMap<String, String> = settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        map.insert(
            "DATABASE_URL".into(),
            "postgres://bosco@localhost/bosco".into(),
        );
        let env = bosco_api::config::validate_env(&map).unwrap();
        let keys = Arc::new(bosco_core::manager_keys(pool.clone(), None));
        let services = Arc::new(
            ModuleServices::new(pool.clone(), keys, rights.clone(), "EUR".into())
                .with_public_url(env.app_url()),
        );
        let manager = rights.manager_for_session(token).await.unwrap();
        let core = services.contract(&NO_RIGHTS, manager);
        assert_eq!(core.public_url(), expected, "public_url for {settings:?}");
    }
}
