//! The people and team routes against a real Postgres, Google mode: the HTTP cases the
//! black-box files do not hold (401, 403 Origin, mass assignment, null field, malformed ids and
//! bodies, body bound) and one pass over every route.
//!
//! `DATABASE_URL=postgres://bosco:bosco@localhost:5432/bosco cargo test -p bosco-api --test people_routes`

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::Response;
use bosco_api::app::{AppOptions, build_app};
use bosco_api::modules::EnabledModules;
use bosco_api::session::{AuthMode, AuthState, WriteLimiter};
use bosco_contract::{PgPool, RightsService};
use bosco_core::accounts::{OidcIdentity, upsert_account_from_oidc};
use bosco_core::sessions::create_session;
use common::with_migrated_pool;
use serde_json::{Value, json};
use tower::ServiceExt;

const ORIGIN: &str = "http://localhost:3000";

fn app(pool: &PgPool) -> Router {
    build_app(AppOptions {
        version: "0.0.0-test",
        web_dist: None,
        api_docs: false,
        auth: Some(AuthState {
            mode: AuthMode::Google {
                public_url: ORIGIN.to_owned(),
            },
            rights: RightsService::new(pool.clone(), false),
            pool: pool.clone(),
            write_limiter: Arc::new(WriteLimiter::default()),
        }),
        google: None,
        modules: EnabledModules::names_only(Vec::new()),
        currency: "EUR".to_owned(),
        master_key: None,
        mailer: None,
        trusted_proxies: Default::default(),
        public_url: "http://localhost:3000".to_owned(),
    })
}

/// A signed-in manager's session cookie.
async fn manager_cookie(pool: &PgPool, subject: &str) -> String {
    let identity = OidcIdentity {
        subject: subject.to_owned(),
        email: format!("{subject}@example.test"),
        display_name: format!("Manager {subject}"),
    };
    let account = upsert_account_from_oidc(pool, &identity).await.unwrap();
    let session = create_session(pool, account.id, 3600).await.unwrap();
    format!("__Host-bosco_session={}", session.token)
}

struct Client {
    app: Router,
    cookie: Option<String>,
    origin: &'static str,
}

impl Client {
    async fn send(&self, method: Method, uri: &str, body: Option<(&str, String)>) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header("origin", self.origin);
        if let Some(cookie) = &self.cookie {
            request = request.header("cookie", cookie);
        }
        let body = match body {
            Some((content_type, text)) => {
                request = request.header("content-type", content_type);
                Body::from(text)
            }
            None => Body::empty(),
        };
        self.app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    async fn json(&self, method: Method, uri: &str, body: Value) -> Response {
        self.send(method, uri, Some(("application/json", body.to_string())))
            .await
    }
}

async fn answer(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, body)
}

async fn signed_in(pool: &PgPool, subject: &str) -> Client {
    Client {
        app: app(pool),
        cookie: Some(manager_cookie(pool, subject).await),
        origin: ORIGIN,
    }
}

#[tokio::test]
async fn people_routes_create_list_read_update() {
    with_migrated_pool(|pool| async move {
        let me = signed_in(&pool, "one").await;
        let (status, created) = answer(
            me.json(
                Method::POST,
                "/api/people",
                json!({"displayName": "  Alpha ", "email": "alpha@example.test"}),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let id = created["id"].as_str().unwrap().to_owned();
        assert_eq!(
            created,
            json!({"id": id, "displayName": "Alpha", "email": "alpha@example.test"})
        );

        let (status, list) = answer(me.send(Method::GET, "/api/people", None).await).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list, json!([created]));

        let target = format!("/api/people/{id}");
        let (status, read) = answer(me.send(Method::GET, &target, None).await).await;
        assert_eq!((status, &read), (StatusCode::OK, &created));

        let (status, renamed) = answer(
            me.json(Method::PATCH, &target, json!({"displayName": "Beta"}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(renamed["displayName"], "Beta");
        assert_eq!(renamed["email"], "alpha@example.test");

        // Express parses only application/json: any other body is {}, so nothing changes.
        let (status, same) = answer(
            me.send(
                Method::PATCH,
                &target,
                Some(("text/plain", "{\"email\":1}".into())),
            )
            .await,
        )
        .await;
        assert_eq!((status, same), (StatusCode::OK, renamed));

        let (status, taken) = answer(
            me.json(
                Method::POST,
                "/api/people",
                json!({"displayName": "Gamma", "email": "ALPHA@example.test"}),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            taken,
            json!({"message": "This email already belongs to another person.",
                   "error": "Conflict", "statusCode": 409})
        );

        // Another manager does not reach the person: 404 with Nest's message.
        let other = signed_in(&pool, "two").await;
        let (status, hidden) = answer(other.send(Method::GET, &target, None).await).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            hidden,
            json!({"message": "No such person among the people you manage.",
                   "error": "Not Found", "statusCode": 404})
        );
        let (status, _) = answer(
            other
                .json(Method::PATCH, &target, json!({"displayName": "X"}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
async fn refuses_without_session_and_from_another_origin() {
    with_migrated_pool(|pool| async move {
        let anonymous = Client {
            app: app(&pool),
            cookie: None,
            origin: ORIGIN,
        };
        for (method, uri) in [
            (Method::GET, "/api/people"),
            (Method::GET, "/api/teams"),
            (Method::POST, "/api/teams"),
            (
                Method::PATCH,
                "/api/people/00000000-0000-0000-0000-000000000000",
            ),
        ] {
            let (status, body) = answer(anonymous.json(method.clone(), uri, json!({})).await).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
            assert_eq!(body, json!({"message": "Unauthorized", "statusCode": 401}));
        }
        let mut foreign = signed_in(&pool, "one").await;
        foreign.origin = "https://evil.example";
        let (status, body) = answer(
            foreign
                .json(
                    Method::POST,
                    "/api/people",
                    json!({"displayName": "A", "email": "a@b.co"}),
                )
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, json!({"message": "Forbidden", "statusCode": 403}));
        let (status, _) = answer(foreign.send(Method::GET, "/api/people", None).await).await;
        assert_eq!(status, StatusCode::OK, "reads need no Origin check");
    })
    .await;
}

#[tokio::test]
async fn refuses_bad_bodies_and_ids_with_nest_messages() {
    with_migrated_pool(|pool| async move {
        let me = signed_in(&pool, "one").await;
        let (status, body) = answer(
            me.json(
                Method::POST,
                "/api/people",
                json!({"displayName": "A", "email": "a@example.test", "managerId": "x"}),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "mass assignment");
        assert_eq!(
            body,
            json!({"message": ["property managerId should not exist"],
                   "error": "Bad Request", "statusCode": 400})
        );

        let (_, created) = answer(
            me.json(
                Method::POST,
                "/api/people",
                json!({"displayName": "A", "email": "a@example.test"}),
            )
            .await,
        )
        .await;
        let target = format!("/api/people/{}", created["id"].as_str().unwrap());
        let (status, body) = answer(
            me.json(Method::PATCH, &target, json!({"email": null}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "null field");
        assert_eq!(
            body["message"],
            json!([
                "email must be shorter than or equal to 320 characters",
                "email must be ASCII",
                "email must be an email",
            ])
        );

        for (method, uri) in [
            (Method::GET, "/api/people/nope"),
            (
                Method::PATCH,
                "/api/people/{00000000-0000-0000-0000-000000000000}",
            ),
            (Method::GET, "/api/teams/nope"),
            (
                Method::DELETE,
                "/api/teams/00000000-0000-0000-0000-000000000000/members/nope",
            ),
        ] {
            let (status, body) = answer(me.json(method.clone(), uri, json!({})).await).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {uri}");
            assert_eq!(
                body,
                json!({"message": "Validation failed (uuid is expected)",
                       "error": "Bad Request", "statusCode": 400}),
                "{method} {uri}"
            );
        }

        let (status, body) = answer(
            me.send(
                Method::POST,
                "/api/teams",
                Some(("application/json", "{\"name\":".into())),
            )
            .await,
        )
        .await;
        assert_eq!(
            (status, body["statusCode"].clone()),
            (StatusCode::BAD_REQUEST, json!(400))
        );

        let large = json!({"name": "x".repeat(110 * 1024)});
        let (status, body) = answer(me.json(Method::POST, "/api/teams", large).await).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(
            body,
            json!({"statusCode": 413, "code": "payload_too_large"})
        );

        let (status, body) = answer(
            me.json(
                Method::POST,
                "/api/teams/00000000-0000-0000-0000-000000000000/members",
                json!({"personId": "12345678-1234-1234-1234-123456789abc"}),
            )
            .await,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["message"], json!(["personId must be a UUID"]));
    })
    .await;
}

#[tokio::test]
async fn team_routes_create_rename_add_and_end_membership() {
    with_migrated_pool(|pool| async move {
        let me = signed_in(&pool, "one").await;
        let (status, team) = answer(
            me.json(Method::POST, "/api/teams", json!({"name": " Platform "}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(team["name"], "Platform");
        let team_path = format!("/api/teams/{}", team["id"].as_str().unwrap());
        let (status, renamed) = answer(
            me.json(Method::PATCH, &team_path, json!({"name": "Core"}))
                .await,
        )
        .await;
        assert_eq!(
            (status, renamed["name"].clone()),
            (StatusCode::OK, json!("Core"))
        );
        let (_, list) = answer(me.send(Method::GET, "/api/teams", None).await).await;
        assert_eq!(list, json!([renamed]));

        let (_, person) = answer(
            me.json(
                Method::POST,
                "/api/people",
                json!({"displayName": "Sam", "email": "sam@example.test"}),
            )
            .await,
        )
        .await;
        let person_id = person["id"].as_str().unwrap().to_owned();
        let members = format!("{team_path}/members");
        let (status, member) = answer(
            me.json(Method::POST, &members, json!({"personId": person_id}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{member}");
        assert_eq!(member["displayName"], "Sam");
        let started = member["startedAt"].as_str().unwrap();
        let iso = regex::Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$").unwrap();
        assert!(iso.is_match(started), "toISOString shape: {started}");
        let (status, again) = answer(
            me.json(Method::POST, &members, json!({"personId": person_id}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            again["message"],
            "This person is already a member of this team."
        );

        let (_, detail) = answer(me.send(Method::GET, &team_path, None).await).await;
        assert_eq!(
            detail,
            json!({"id": renamed["id"], "name": "Core", "members": [member]})
        );

        let membership = format!("{members}/{person_id}");
        let (status, _) = answer(me.send(Method::DELETE, &membership, None).await).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, ended) = answer(me.send(Method::DELETE, &membership, None).await).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            ended["message"],
            "No such current member in this team among the people you manage."
        );

        // Another manager: the team first ("no team"), then the person.
        let other = signed_in(&pool, "two").await;
        let (status, body) = answer(other.send(Method::GET, &team_path, None).await).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["message"], "No such team among your teams.");
        let (_, own) = answer(
            other
                .json(Method::POST, "/api/teams", json!({"name": "Other"}))
                .await,
        )
        .await;
        let own_members = format!("/api/teams/{}/members", own["id"].as_str().unwrap());
        let (status, body) = answer(
            other
                .json(Method::POST, &own_members, json!({"personId": person_id}))
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            body["message"],
            "No such person among the people you manage."
        );
        let (status, body) = answer(
            other
                .send(Method::DELETE, &format!("{own_members}/{person_id}"), None)
                .await,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            body["message"],
            "No such current member in this team among the people you manage."
        );
    })
    .await;
}
