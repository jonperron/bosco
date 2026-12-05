use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{AppOptions, SECURITY_HEADERS, build_app, has_dot_segment, is_api_path};
use crate::modules::EnabledModules;

const INDEX: &str = "<!doctype html><html><body><div id=\"root\"></div></body></html>";

/// A web distribution under a dot segment, with dotfiles that must stay private.
struct WebDist {
    root: PathBuf,
    dist: PathBuf,
}

impl WebDist {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("bosco-api-{name}-{}", std::process::id()));
        let dist = root.join(".dotted").join("dist");
        std::fs::create_dir_all(dist.join(".git")).unwrap();
        std::fs::create_dir_all(dist.join("assets")).unwrap();
        std::fs::write(dist.join("index.html"), INDEX).unwrap();
        std::fs::write(dist.join("assets").join("app.js"), "console.log('app')").unwrap();
        std::fs::write(dist.join(".secret"), "SECRET-VALUE").unwrap();
        std::fs::write(dist.join(".git").join("config"), "SECRET-GIT").unwrap();
        Self { root, dist }
    }
}

impl Drop for WebDist {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

fn app(web_dist: Option<&Path>, api_docs: bool) -> Router {
    build_app(AppOptions {
        auth: None,
        modules: EnabledModules::names_only(Vec::new()),
        currency: "EUR".to_owned(),
        master_key: None,
        mailer: None,
        trusted_proxies: Default::default(),
        public_url: "http://localhost:3000".to_owned(),
        version: "9.9.9-test",
        web_dist: web_dist.map(Path::to_path_buf),
        api_docs,
        google: None,
    })
}

async fn send(app: &Router, method: Method, uri: &str) -> Response {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn get(app: &Router, uri: &str) -> Response {
    send(app, Method::GET, uri).await
}

async fn text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn json_body(response: Response) -> Value {
    serde_json::from_str(&text(response).await).unwrap()
}

#[tokio::test]
async fn health_answers_the_typed_payload() {
    let response = get(&app(None, false), "/api/health").await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["status"], "ok");
    assert_eq!(body["version"], "9.9.9-test");
    assert!(body["uptimeSeconds"].as_u64().is_some(), "{body}");
    assert_eq!(body.as_object().unwrap().len(), 3, "{body}");
}

#[tokio::test]
async fn security_headers_are_sent_on_api_spa_and_error_responses() {
    let dist = WebDist::new("headers");
    let app = app(Some(&dist.dist), false);
    for uri in ["/api/health", "/", "/assets/app.js", "/api/nonexistent"] {
        let response = get(&app, uri).await;
        let headers = response.headers();
        for (name, value) in SECURITY_HEADERS {
            assert_eq!(headers.get(name).unwrap(), value, "{name} on {uri}");
        }
        assert!(
            headers.get("x-powered-by").is_none(),
            "x-powered-by on {uri}"
        );
        let csp = headers
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("script-src 'self'"), "{uri}");
        assert!(!csp.contains("upgrade-insecure-requests"), "{uri}");
    }
}

#[tokio::test]
async fn docs_json_is_off_by_default_and_carries_health_when_on() {
    assert_eq!(
        get(&app(None, false), "/api/docs-json").await.status(),
        StatusCode::NOT_FOUND
    );
    let response = get(&app(None, true), "/api/docs-json").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(json_body(response).await["paths"]["/api/health"].is_object());
}

#[tokio::test]
async fn unknown_api_routes_answer_the_nest_404_never_the_spa() {
    let dist = WebDist::new("api-404");
    let app = app(Some(&dist.dist), false);
    for uri in [
        "/api/nonexistent",
        "/api/a/b",
        "/api",
        "/API/nonexistent",
        "/api/x?q=1",
    ] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "GET {uri}");
        let body = json_body(response).await;
        let expected = json!({
            "message": format!("Cannot GET {uri}"),
            "error": "Not Found",
            "statusCode": 404,
        });
        assert_eq!(body, expected, "GET {uri}");
    }
}

#[tokio::test]
async fn the_web_dist_serves_files_and_falls_back_for_client_routes() {
    let dist = WebDist::new("spa");
    let app = app(Some(&dist.dist), false);
    for uri in ["/", "/some/client/route", "/people/42"] {
        let response = get(&app, uri).await;
        assert_eq!(response.status(), StatusCode::OK, "GET {uri}");
        assert!(text(response).await.contains("id=\"root\""), "GET {uri}");
    }
    let asset = get(&app, "/assets/app.js").await;
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(text(asset).await, "console.log('app')");
    let head = send(&app, Method::HEAD, "/people/42").await;
    assert_eq!(head.status(), StatusCode::OK);
}

#[tokio::test]
async fn dotfiles_inside_the_web_dist_are_never_served() {
    let dist = WebDist::new("dotfiles");
    let app = app(Some(&dist.dist), false);
    for uri in [
        "/.secret",
        "/.git/config",
        "/assets/%2e%2e/.secret",
        "/%2esecret",
        "/%2Egit/config",
    ] {
        let body = text(get(&app, uri).await).await;
        assert!(!body.contains("SECRET"), "GET {uri}");
    }
}

#[tokio::test]
async fn other_methods_and_a_missing_web_dist_answer_the_nest_404() {
    let dist = WebDist::new("methods");
    let response = send(&app(Some(&dist.dist), false), Method::POST, "/people").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(response).await["message"], "Cannot POST /people");
    let response = get(&app(None, false), "/").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(response).await["message"], "Cannot GET /");
}

#[test]
fn api_paths_match_in_any_case_and_only_on_a_segment() {
    for path in ["/api", "/api/", "/API/health", "/Api/a/b"] {
        assert!(is_api_path(path), "{path}");
    }
    for path in ["/", "/apix", "/ap", "/people/api", "/apis/x"] {
        assert!(!is_api_path(path), "{path}");
    }
}

#[test]
fn dot_segments_are_found_encoded_or_not() {
    for path in [
        "/.secret",
        "/a/.git/config",
        "/%2esecret",
        "/assets/%2e%2e/x",
    ] {
        assert!(has_dot_segment(path), "{path}");
    }
    for path in ["/", "/assets/app.js", "/people/42", "/file.name"] {
        assert!(!has_dot_segment(path), "{path}");
    }
}

#[test]
fn an_explicit_web_dist_becomes_absolute() {
    let resolved = super::resolve_web_dist(Some("relative/dist"))
        .unwrap()
        .unwrap();
    assert!(resolved.is_absolute());
    assert!(resolved.ends_with("relative/dist"));
    let absolute = super::resolve_web_dist(Some("/srv/web")).unwrap().unwrap();
    assert_eq!(absolute, PathBuf::from("/srv/web"));
}

#[tokio::test]
async fn a_wrong_method_on_a_route_answers_the_nest_404() {
    let app = app(None, false);
    let response = send(&app, Method::POST, "/api/health").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        json_body(response).await["message"],
        "Cannot POST /api/health"
    );
    assert_eq!(
        send(&app, Method::HEAD, "/api/health").await.status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::HEAD, "/api/nope").await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn a_directory_is_never_redirected_so_no_protocol_relative_location() {
    let dist = WebDist::new("redirect");
    let app = app(Some(&dist.dist), false);
    for uri in ["//assets", "/assets", "//assets/"] {
        let response = get(&app, uri).await;
        assert!(
            !response.status().is_redirection(),
            "GET {uri}: {}",
            response.status()
        );
        assert!(response.headers().get("location").is_none(), "GET {uri}");
        assert!(text(response).await.contains("id=\"root\""), "GET {uri}");
    }
}
