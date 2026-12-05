//! Public module routes (spec C3): what a module with the `public` right serves under
//! `/api/public/modules/<name>`, with no session. The core adds the app's own origin check (as
//! for sessions: CSRF in Google mode, the loopback rule in local mode), a write limit per client
//! IP, a body cap, `Cache-Control: no-store`, and strips cookies both ways; it inserts no
//! `CoreContract`, so a public handler reaches its own tables only.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::HeaderMap;
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, COOKIE, HeaderValue, SET_COOKIE};
use axum::middleware::{Next, from_fn_with_state, map_response};
use axum::response::{IntoResponse, Response};
use bosco_contract::http::JSON_BODY_LIMIT;
use bosco_contract::{Module, ModuleDatabase, ModuleRight};

use crate::error::ApiError;
use crate::session::{AuthMode, LimitKey, WriteLimiter, assert_from_the_app, is_safe};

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
pub fn router(mode: &AuthMode, hosted: &[(&'static dyn Module, ModuleDatabase)]) -> Router {
    // One window per client across every public module: a flood on one form counts for all.
    let guarded = Guarded {
        mode: mode.clone(),
        limiter: Arc::new(WriteLimiter::default()),
    };
    let mut router = Router::new();
    for (module, db) in hosted {
        let manifest = module.manifest();
        if !manifest.rights.contains(&ModuleRight::Public) {
            continue;
        }
        let routes = module
            .public_routes(db.clone())
            .layer(DefaultBodyLimit::max(JSON_BODY_LIMIT))
            .layer(from_fn_with_state(guarded.clone(), guard))
            .layer(map_response(harden_response));
        router = router.nest(&format!("/api/public/modules/{}", manifest.name), routes);
    }
    router
}

/// The client behind `peer`. From a loopback peer (a TLS proxy on the same host, which must
/// append or overwrite `X-Forwarded-For`, as nginx's `$proxy_add_x_forwarded_for` and Caddy do),
/// the right-most hop is the address that proxy saw; anything to its left is the client's own
/// claim. From any other peer the header is the client's claim, ignored. A missing or malformed
/// hop falls back to the peer.
/// shortcut: a proxy reaching the API over a Docker network is not loopback (the compose `bosco`
/// service sees Docker's bridge gateway), so its clients share one window; a trusted-proxy
/// setting or host networking would cover it.
fn client_ip(peer: Option<IpAddr>, headers: &HeaderMap) -> Option<IpAddr> {
    let peer = peer?;
    let loopback = match peer {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    };
    if !loopback {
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

#[derive(Clone)]
struct Guarded {
    mode: AuthMode,
    limiter: Arc<WriteLimiter<ClientKey>>,
}

/// Refuses what the app itself would not send, counts writes per client and strips credentials:
/// a public handler never sees a session.
async fn guard(
    State(Guarded { mode, limiter }): State<Guarded>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Err(refused) = assert_from_the_app(&mode, request.method(), request.headers()) {
        return refused.into_response();
    }
    if !is_safe(request.method()) {
        let peer = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip());
        let client = client_ip(peer, request.headers());
        if let Some(retry_after) = limiter.hit(ClientKey::of(client), Instant::now()) {
            return ApiError::TooManyWrites { retry_after }.into_response();
        }
    }
    request.headers_mut().remove(COOKIE);
    request.headers_mut().remove(AUTHORIZATION);
    next.run(request).await
}

/// A token page or answer is never stored by a browser or a shared cache, and sets no cookie
/// (a public handler must not touch the app's session).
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

    fn client(peer: Option<&str>, forwarded: &[&str]) -> Option<IpAddr> {
        let mut headers = HeaderMap::new();
        for line in forwarded {
            headers.append("x-forwarded-for", line.parse().unwrap());
        }
        client_ip(peer.map(|ip| ip.parse().unwrap()), &headers)
    }

    #[test]
    fn trusts_the_right_most_forwarded_hop_from_a_loopback_peer_only() {
        let ip = |text: &str| Some(text.parse::<IpAddr>().unwrap());
        for peer in ["127.0.0.1", "127.8.9.1", "::1", "::ffff:127.0.0.1"] {
            assert_eq!(
                client(Some(peer), &["198.51.100.1, 192.0.2.20"]),
                ip("192.0.2.20"),
                "loopback {peer}"
            );
        }
        assert_eq!(
            client(Some("127.0.0.1"), &["198.51.100.1", " 2001:db8::5 "]),
            ip("2001:db8::5"),
            "last hop of the last line, trimmed"
        );
        assert_eq!(
            client(Some("203.0.113.5"), &["192.0.2.20"]),
            ip("203.0.113.5"),
            "another peer: the header is ignored"
        );
        assert_eq!(
            client(Some("::ffff:203.0.113.5"), &["192.0.2.20"]),
            ip("::ffff:203.0.113.5"),
            "an IPv4-mapped peer that is not loopback: the header is ignored"
        );
        assert_eq!(
            client(Some("172.17.0.1"), &["192.0.2.20"]),
            ip("172.17.0.1"),
            "Docker's bridge gateway is not loopback"
        );
        for malformed in [
            "",
            "192.0.2.20,",
            "192.0.2.20:443",
            "[2001:db8::5]",
            "unknown",
        ] {
            assert_eq!(
                client(Some("127.0.0.1"), &[malformed]),
                ip("127.0.0.1"),
                "malformed {malformed:?}: the peer"
            );
        }
        assert_eq!(client(Some("::1"), &[]), ip("::1"), "no header: the peer");
        assert_eq!(client(None, &["192.0.2.20"]), None, "no peer: no client");
    }
}
