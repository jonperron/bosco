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
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, COOKIE, HeaderValue, SET_COOKIE};
use axum::middleware::{Next, from_fn_with_state, map_response};
use axum::response::{IntoResponse, Response};
use bosco_contract::http::JSON_BODY_LIMIT;
use bosco_contract::{Module, ModuleDatabase, ModuleRight};

use crate::error::ApiError;
use crate::session::{AuthMode, LimitKey, WriteLimiter, assert_from_the_app, is_safe};

/// A client as the write limit counts it: its IPv4 address, or the /64 of its IPv6 address (one
/// host holds a whole /64, so rotating the interface id must not reset its window).
/// shortcut: the TCP peer, so behind a reverse proxy every client shares the proxy's window;
/// read a trusted forwarded header once a proxy setting exists.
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
        if let Some(retry_after) = limiter.hit(ClientKey::of(peer), Instant::now()) {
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
}
