//! The axum application: routes, security headers, the built frontend and its SPA fallback.
//! A port of `apps/api/src/app.factory.ts`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::Router;
use axum::extract::Request;
use axum::http::header::{HeaderName, HeaderValue};
use axum::http::{Method, StatusCode, Uri};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bosco_core::MasterKey;
use serde_json::json;
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

use crate::auth::{self, GoogleSignIn};
use crate::gdpr;
use crate::health::{HealthState, get_health};
use crate::modules::{self, EnabledModules};
use crate::openapi;
use crate::session::{self, AuthState};
use crate::trusted_proxies::TrustedProxies;
use crate::{manager_keys, people, people_import, teams};
use bosco_contract::{FeedFetcher, Mailer, ManagerKeys, ModuleServices, PgPool};

/// Helmet's headers as the Nest API configures them: its default CSP without
/// `upgrade-insecure-requests` (it would break the SPA's own scripts on a plain-HTTP LAN
/// install) and HSTS without `includeSubDomains` (the app does not own its subdomains).
const SECURITY_HEADERS: [(&str, &str); 12] = [
    (
        "content-security-policy",
        "default-src 'self';base-uri 'self';font-src 'self' https: data:;\
         form-action 'self';frame-ancestors 'self';img-src 'self' data:;object-src 'none';\
         script-src 'self';script-src-attr 'none';style-src 'self' https: 'unsafe-inline'",
    ),
    ("cross-origin-opener-policy", "same-origin"),
    ("cross-origin-resource-policy", "same-origin"),
    ("origin-agent-cluster", "?1"),
    ("referrer-policy", "no-referrer"),
    ("strict-transport-security", "max-age=31536000"),
    ("x-content-type-options", "nosniff"),
    ("x-dns-prefetch-control", "off"),
    ("x-download-options", "noopen"),
    ("x-frame-options", "SAMEORIGIN"),
    ("x-permitted-cross-domain-policies", "none"),
    ("x-xss-protection", "0"),
];

/// Where the default web distribution sits in the repository: `apps/web/dist`.
const SIBLING_WEB_DIST: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../apps/web/dist");

/// What the application is built from; `main` fills it from the environment.
pub struct AppOptions {
    /// Version reported by the health route.
    pub version: &'static str,
    /// Directory of the built frontend to serve; `None` keeps the API only.
    pub web_dist: Option<PathBuf>,
    /// Serve the OpenAPI document at `/api/docs-json`.
    pub api_docs: bool,
    /// Sessions and the session routes; `None` builds the app without them (no database).
    pub auth: Option<AuthState>,
    /// Google sign-in; `None` in local mode, where its routes answer 404.
    pub google: Option<GoogleSignIn>,
    /// `BOSCO_MODULES`: the modules listed, mounted and queued core events for.
    pub modules: EnabledModules,
    /// `BOSCO_CURRENCY`, as validated: the modules' contract answers it.
    pub currency: String,
    /// The master key `bosco_core::load_master_key` returned at startup; `None` without a key
    /// file (key creation answers 501).
    pub master_key: Option<MasterKey>,
    /// Outbound mail for modules with the `mail` right (`SMTP_URL`); `None` when unset.
    pub mailer: Option<Mailer>,
    /// `TRUSTED_PROXIES`: whose `X-Forwarded-For` the public routes' write limit believes.
    pub trusted_proxies: TrustedProxies,
    /// The install's address for links in mail ([`crate::config::Env::app_url`]).
    pub public_url: String,
}

/// Resolves the web distribution: the explicit `WEB_DIST` (relative to the working directory)
/// first, then `apps/web/dist` of this repository when it exists, else none.
pub fn resolve_web_dist(web_dist: Option<&str>) -> std::io::Result<Option<PathBuf>> {
    match web_dist {
        Some(dir) => std::path::absolute(dir).map(Some),
        None => {
            let sibling = Path::new(SIBLING_WEB_DIST);
            Ok(sibling.is_dir().then(|| sibling.to_path_buf()))
        }
    }
}

/// What the core lends its background work (the job runner): built with the app, shared with
/// its routes.
pub struct CoreServices {
    pub modules: Arc<ModuleServices>,
    pub keys: Arc<ManagerKeys>,
    /// The core pool.
    pub pool: PgPool,
}

/// Builds the application, without listening.
pub fn build_app(options: AppOptions) -> Router {
    build_app_with_services(options).0
}

/// [`build_app`] with another feed fetcher for the modules: for tests, whose feeds are served
/// on loopback (`FeedFetcher::allowing_loopback_for_tests`, bosco-contract's `test-support`).
pub fn build_app_with_fetcher(options: AppOptions, fetcher: FeedFetcher) -> Router {
    build(options, Some(fetcher)).0
}

/// [`build_app`], also answering the services the job runner needs; `None` without a database.
pub fn build_app_with_services(options: AppOptions) -> (Router, Option<CoreServices>) {
    build(options, None)
}

fn build(options: AppOptions, fetcher: Option<FeedFetcher>) -> (Router, Option<CoreServices>) {
    let mut core = None;
    let health = HealthState {
        version: options.version,
        started: Instant::now(),
    };
    let mut router = Router::new()
        .route("/api/health", get(get_health).with_state(health))
        .merge(auth::routes(options.google));
    if options.api_docs {
        router = router.route("/api/docs-json", get(docs_json));
    }
    if let Some(auth) = options.auth {
        let pool = auth.pool.clone();
        let keys = Arc::new(bosco_core::manager_keys(
            auth.pool.clone(),
            options.master_key,
        ));
        let services = ModuleServices::new(
            auth.pool.clone(),
            Arc::clone(&keys),
            auth.rights.clone(),
            options.currency,
        )
        .with_mailer(options.mailer)
        .with_public_url(options.public_url);
        let module_services = Arc::new(match fetcher {
            Some(fetcher) => services.with_fetcher(fetcher),
            None => services,
        });
        router = router
            .merge(gdpr::router(
                auth.clone(),
                Arc::clone(&module_services),
                options.modules.hosted.clone(),
                options
                    .modules
                    .erasure
                    .clone()
                    .map(|modules| gdpr::EraseModules {
                        modules,
                        keys: Arc::clone(&keys),
                    }),
            ))
            .merge(session::router(auth.clone()))
            .merge(people::router(auth.clone()))
            .merge(people_import::router(
                auth.clone(),
                options
                    .modules
                    .hosted
                    .iter()
                    .map(|(module, _)| module.manifest()),
            ))
            .merge(manager_keys::router(auth.clone(), Arc::clone(&keys)))
            .merge(modules::router(
                auth.clone(),
                Arc::clone(&module_services),
                options.modules,
                &options.trusted_proxies,
            ))
            .merge(teams::router(auth));
        core = Some(CoreServices {
            modules: module_services,
            keys,
            pool,
        });
    }
    let web_dist = options.web_dist;
    // Routes alone: their misses (no path, or another method) are answered by `fallback`, with
    // the original target; a 404 a handler answers itself is kept.
    let routes = router
        .fallback(route_miss)
        .method_not_allowed_fallback(route_miss);
    let app = Router::new()
        .fallback(move |request: Request| fallback(routes.clone(), web_dist.clone(), request))
        .layer(map_response(security_headers));
    (app, core)
}

/// Marks a response as "no route here", for `fallback` to answer Nest's 404.
#[derive(Clone, Copy)]
struct RouteMiss;

async fn route_miss() -> Response {
    let mut response = StatusCode::NOT_FOUND.into_response();
    response.extensions_mut().insert(RouteMiss);
    response
}

/// Express routes ignore case and a trailing slash: `/API/Health/` reaches `/api/health`.
fn normalize_api_uri(uri: &Uri) -> Option<Uri> {
    let path = uri.path();
    let trimmed = path
        .strip_suffix('/')
        .filter(|rest| !rest.is_empty())
        .unwrap_or(path);
    // Public and ingest module routes are the module's own: only their prefix,
    // `/api/{public,ingest}/modules/<name>`, ignores case; the rest is kept as sent.
    let is_module_own = trimmed.get(..12).is_some_and(|start| {
        start.eq_ignore_ascii_case("/api/public/") || start.eq_ignore_ascii_case("/api/ingest/")
    });
    let normalized = if is_module_own {
        let mut segments = trimmed.splitn(6, '/');
        let prefix: Vec<String> = segments
            .by_ref()
            .take(5)
            .map(str::to_ascii_lowercase)
            .collect();
        segments.fold(prefix.join("/"), |path, rest| format!("{path}/{rest}"))
    } else {
        trimmed.to_ascii_lowercase()
    };
    let target = match uri.query() {
        Some(query) => format!("{normalized}?{query}"),
        None => normalized,
    };
    target.parse().ok()
}

async fn docs_json() -> Response {
    match openapi::document() {
        Ok(document) => Json(document).into_response(),
        Err(error) => {
            tracing::error!("could not build the OpenAPI document: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in SECURITY_HEADERS {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    response
}

/// `/api` and below, in any case (Express routes ignore case).
fn is_api_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 4
        && bytes
            .get(..4)
            .is_some_and(|start| start.eq_ignore_ascii_case(b"/api"))
        && matches!(bytes.get(4), None | Some(b'/'))
}

/// A segment starting with a dot, once percent-decoded: such files are never served.
fn has_dot_segment(path: &str) -> bool {
    percent_encoding::percent_decode_str(path)
        .decode_utf8_lossy()
        .split('/')
        .any(|segment| segment.starts_with('.'))
}

/// Unmatched requests: a file of the web distribution, the SPA's `index.html` for client-side
/// routes (GET and HEAD outside `/api`), else Nest's JSON 404.
async fn fallback(routes: Router, web_dist: Option<PathBuf>, request: Request) -> Response {
    if is_api_path(request.uri().path()) {
        let (mut parts, body) = request.into_parts();
        let original = Request::from_parts(parts.clone(), axum::body::Body::empty());
        if let Some(uri) = normalize_api_uri(&parts.uri) {
            parts.uri = uri;
        }
        let response = match routes.oneshot(Request::from_parts(parts, body)).await {
            Ok(response) => response,
            Err(infallible) => match infallible {},
        };
        return match response.extensions().get::<RouteMiss>() {
            Some(RouteMiss) => not_found(&original),
            None => response,
        };
    }
    let spa = matches!(*request.method(), Method::GET | Method::HEAD);
    match web_dist {
        Some(dir) if spa => {
            let index = ServeFile::new(dir.join("index.html"));
            // Dotfiles stay private, as with Express static `dotfiles: 'ignore'`: their path
            // falls through to the SPA like any unknown route.
            let served = if has_dot_segment(request.uri().path()) {
                index.oneshot(request).await
            } else {
                ServeDir::new(dir)
                    // Its redirect keeps a leading `//`: a protocol-relative Location.
                    .redirect_to_trailing_slash(false)
                    .fallback(index)
                    .oneshot(request)
                    .await
            };
            match served {
                Ok(response) => response.into_response(),
                Err(infallible) => match infallible {},
            }
        }
        _ => not_found(&request),
    }
}

/// The body Nest answers for a route it does not know.
fn not_found(request: &Request) -> Response {
    let target = request
        .uri()
        .path_and_query()
        .map_or("/", |target| target.as_str());
    let body = json!({
        "message": format!("Cannot {} {target}", request.method()),
        "error": "Not Found",
        "statusCode": 404,
    });
    (StatusCode::NOT_FOUND, Json(body)).into_response()
}

#[cfg(test)]
mod tests;
