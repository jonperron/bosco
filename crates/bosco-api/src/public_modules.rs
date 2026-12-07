//! Public module routes (spec C3): what a module with the `public` right serves under
//! `/api/public/modules/<name>`, with no session. The core adds the app's own origin check (as
//! for sessions: CSRF in Google mode, the loopback rule in local mode), a write limit per client
//! IP, a body cap, `Cache-Control: no-store`, and strips cookies both ways; it inserts no
//! `CoreContract`, so a public handler reaches its own tables only.
//!
//! Ingest routes (the `ingest` right, under `/api/ingest/modules/<name>`) get the same guard
//! for a machine client: no origin check (a CI pipeline sends none; in local mode the loopback
//! rule still applies), a well-formed `Authorization: Bearer` token required (401 otherwise),
//! handed to the handler as its `IngestBearer` extension with the raw header stripped, and a
//! write limit of their own.
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::HeaderMap;
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, COOKIE, HeaderValue, SET_COOKIE};
use axum::middleware::{Next, from_fn_with_state, map_response};
use axum::response::{IntoResponse, Response};
use bosco_contract::http::{HttpError, JSON_BODY_LIMIT};
use bosco_contract::{IngestBearer, Module, ModuleDatabase, ModuleRight, PublicTokenHash};

use crate::error::ApiError;
use crate::session::{AuthMode, LimitKey, WriteLimiter, assert_from_the_app, is_safe};
use crate::trusted_proxies::TrustedProxies;

/// A client as the write limit counts it: its IPv4 address, or the /64 of its IPv6 address (one
/// host holds a whole /64, so rotating the interface id must not reset its window).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ClientKey(IpAddr);

impl ClientKey {
    /// `None` (no peer address: a request not served by [`crate::serve`], as in tests) counts as
    /// one shared client.
    pub fn of(peer: Option<IpAddr>) -> Self {
        let ip = match peer {
            None => IpAddr::from([0, 0, 0, 0]),
            Some(IpAddr::V4(v4)) => IpAddr::V4(v4),
            Some(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
                Some(v4) => IpAddr::V4(v4),
                None => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX))),
            },
        };
        Self(ip)
    }
}

impl LimitKey for ClientKey {
    fn describe(&self) -> String {
        // An IP address is personal data: the warning says only that the limit was reached.
        "a public client".to_owned()
    }
}

/// Mounts the public routes of every enabled module whose manifest has the `public` right; the
/// others get nothing mounted, so their paths answer the core's 404.
pub fn router(
    mode: &AuthMode,
    trusted: &TrustedProxies,
    hosted: &[(&'static dyn Module, ModuleDatabase)],
) -> Router {
    let guarded = Guarded::new(mode, Client::App, trusted);
    mount(
        hosted,
        ModuleRight::Public,
        "public",
        guarded,
        |module, db| module.public_routes(db),
    )
}

/// Mounts the ingest routes of every enabled module whose manifest has the `ingest` right, the
/// same way, for machine clients.
pub fn ingest_router(
    mode: &AuthMode,
    trusted: &TrustedProxies,
    hosted: &[(&'static dyn Module, ModuleDatabase)],
) -> Router {
    let guarded = Guarded::new(mode, Client::Machine, trusted);
    mount(
        hosted,
        ModuleRight::Ingest,
        "ingest",
        guarded,
        |module, db| module.ingest_routes(db),
    )
}

fn mount(
    hosted: &[(&'static dyn Module, ModuleDatabase)],
    right: ModuleRight,
    prefix: &str,
    guarded: Guarded,
    routes_of: impl Fn(&dyn Module, ModuleDatabase) -> Router,
) -> Router {
    let mut router = Router::new();
    for (module, db) in hosted {
        let manifest = module.manifest();
        if !manifest.rights.contains(&right) {
            continue;
        }
        let routes = routes_of(*module, db.clone())
            .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
            .layer(from_fn_with_state(guarded.clone(), guard))
            .layer(map_response(harden_response));
        router = router.nest(&format!("/api/{prefix}/modules/{}", manifest.name), routes);
    }
    router
}

/// The client behind `peer`. From a peer inside `TRUSTED_PROXIES` (a TLS proxy, which must
/// append or overwrite `X-Forwarded-For`, as nginx's `$proxy_add_x_forwarded_for` and Caddy do),
/// the right-most hop is the address that proxy saw; anything to its left is the client's own
/// claim. From any other peer, loopback included, the header is the client's claim, ignored. A
/// missing or malformed hop falls back to the peer.
fn client_ip(
    peer: Option<IpAddr>,
    headers: &HeaderMap,
    trusted: &TrustedProxies,
) -> Option<IpAddr> {
    let peer = peer?;
    if !trusted.contains(peer) {
        return Some(peer);
    }
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|line| line.to_str().ok())
        .and_then(|line| line.rsplit(',').next())
        .and_then(|hop| hop.trim().parse().ok());
    Some(forwarded.unwrap_or(peer))
}

/// Who calls a set of routes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Client {
    /// The app's own pages: the origin check applies and `Authorization` is stripped.
    App,
    /// A machine (CI): no origin to check (in local mode, still the loopback rule), and a
    /// well-formed bearer token is required; the handler gets its [`IngestBearer`].
    Machine,
}

#[derive(Clone)]
struct Guarded {
    mode: AuthMode,
    client: Client,
    trusted: TrustedProxies,
    limiter: Arc<WriteLimiter<ClientKey>>,
}

impl Guarded {
    /// One window per client across every module of a kind, so a flood on one counts for all;
    /// each kind has its own limiter, so a CI flood does not block survey answers.
    fn new(mode: &AuthMode, client: Client, trusted: &TrustedProxies) -> Self {
        Self {
            mode: mode.clone(),
            client,
            trusted: trusted.clone(),
            limiter: Arc::new(WriteLimiter::default()),
        }
    }
}

/// Refuses what the app itself would not send (an ingest call without a well-formed bearer
/// token: deny by default, before any module code), counts writes per client and strips
/// credentials: a public or ingest handler never sees a session or a raw token.
async fn guard(
    State(Guarded {
        mode,
        client,
        trusted,
        limiter,
    }): State<Guarded>,
    mut request: Request,
    next: Next,
) -> Response {
    // A machine sends no origin; in local mode it still passes the loopback rule (DNS rebinding).
    let from_the_app = client == Client::App || matches!(mode, AuthMode::Local { .. });
    if from_the_app
        && let Err(refused) = assert_from_the_app(&mode, request.method(), request.headers())
    {
        return refused.into_response();
    }
    if client == Client::Machine {
        let Some(hash) = PublicTokenHash::of_bearer(request.headers()) else {
            return HttpError::Unauthorized.into_response();
        };
        request.extensions_mut().insert(IngestBearer(hash));
    }
    if !is_safe(request.method()) {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip());
        let caller_ip = client_ip(peer, request.headers(), &trusted);
        if let Some(retry_after) = limiter.hit(ClientKey::of(caller_ip), Instant::now()) {
            return ApiError::TooManyWrites { retry_after }.into_response();
        }
    }
    request.headers_mut().remove(COOKIE);
    request.headers_mut().remove(AUTHORIZATION);
    next.run(request).await
}

/// A token page, answer or ingest reply is never stored by a browser or a shared cache, and
/// sets no cookie (a public or ingest handler must not touch the app's session).
async fn harden_response(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.remove(SET_COOKIE);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(ip: &str) -> ClientKey {
        ClientKey::of(Some(ip.parse().unwrap()))
    }

    #[test]
    fn counts_ipv4_as_is_and_ipv6_by_its_64() {
        assert_eq!(key("192.0.2.10"), key("::ffff:192.0.2.10"), "IPv4-mapped");
        assert_ne!(key("192.0.2.10"), key("192.0.2.11"));
        assert_eq!(
            key("2001:db8:1:2::1"),
            key("2001:db8:1:2:ffff::9"),
            "same /64"
        );
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"), "other /64");
        assert_eq!(
            ClientKey::of(None),
            key("0.0.0.0"),
            "no peer: one shared client"
        );
    }

    fn client(trusted: &str, peer: Option<&str>, forwarded: &[&str]) -> Option<IpAddr> {
        let mut headers = HeaderMap::new();
        for line in forwarded {
            headers.append("x-forwarded-for", line.parse().unwrap());
        }
        let trusted = TrustedProxies::parse(trusted).unwrap();
        client_ip(peer.map(|ip| ip.parse().unwrap()), &headers, &trusted)
    }

    #[test]
    fn trusts_the_right_most_forwarded_hop_from_a_trusted_peer_only() {
        let ip = |text: &str| Some(text.parse::<IpAddr>().unwrap());
        let trusted = "172.17.0.1/32, fd00::/8";
        for peer in ["172.17.0.1", "::ffff:172.17.0.1", "fd00::2"] {
            assert_eq!(
                client(trusted, Some(peer), &["198.51.100.1, 192.0.2.20"]),
                ip("192.0.2.20"),
                "trusted {peer}"
            );
        }
        assert_eq!(
            client(
                trusted,
                Some("172.17.0.1"),
                &["198.51.100.1", " 2001:db8::5 "]
            ),
            ip("2001:db8::5"),
            "last hop of the last line, trimmed"
        );
        for peer in ["203.0.113.5", "::ffff:203.0.113.5", "127.0.0.1", "::1"] {
            assert_eq!(
                client(trusted, Some(peer), &["192.0.2.20"]),
                ip(peer),
                "{peer} is outside the ranges: the header is ignored"
            );
        }
        assert_eq!(
            client("", Some("127.0.0.1"), &["192.0.2.20"]),
            ip("127.0.0.1"),
            "TRUSTED_PROXIES unset: loopback is not trusted either"
        );
        for malformed in [
            "",
            "192.0.2.20,",
            "192.0.2.20:443",
            "[2001:db8::5]",
            "unknown",
        ] {
            assert_eq!(
                client(trusted, Some("172.17.0.1"), &[malformed]),
                ip("172.17.0.1"),
                "malformed {malformed:?}: the peer"
            );
        }
        assert_eq!(
            client(trusted, Some("fd00::2"), &[]),
            ip("fd00::2"),
            "no header: the peer"
        );
        assert_eq!(
            client(trusted, None, &["192.0.2.20"]),
            None,
            "no peer: no client"
        );
    }
}
