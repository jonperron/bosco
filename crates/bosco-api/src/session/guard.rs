//! The request checks of Nest's `SessionGuard` (`apps/api/src/auth/session.guard.ts`): the session
//! cookie, the Origin check on writes and, in local mode, the own-loopback-origin check.

use axum::http::header::{COOKIE, HOST, ORIGIN};
use axum::http::{HeaderMap, Method};

use crate::error::ApiError;

// __Host-: Secure, path /, no Domain, so a sibling subdomain cannot plant or overwrite it.
pub const SESSION_COOKIE: &str = "__Host-bosco_session";

const LOOPBACK_NAMES: [&str; 3] = ["127.0.0.1", "localhost", "[::1]"];
const PROXY_HEADERS: [&str; 3] = ["x-forwarded-for", "forwarded", "via"];

/// Reads change nothing: they stay open to every origin and are never counted as writes.
pub fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// The value of the first cookie named `name`, or `None` if absent or not percent-decodable
/// (Nest's `readCookie`: `decodeURIComponent`, a malformed value reads as no cookie).
pub fn read_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    // Node joins repeated Cookie headers with "; ".
    let joined = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join("; ");
    let raw = joined.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key.trim() == name).then(|| value.trim())
    })?;
    decode_uri_component(raw)
}

/// `decodeURIComponent`: every `%` starts two hex digits and the bytes are UTF-8, else `None`.
fn decode_uri_component(raw: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            // Two hex digits exactly: from_str_radix alone would take a leading `+`.
            let pair = tail
                .get(..2)
                .filter(|pair| pair.iter().all(u8::is_ascii_hexdigit))?;
            let hex = std::str::from_utf8(pair).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = tail.get(2..)?;
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

/// The Origin header; `None` when absent, repeated or not text (Node would join a repeated
/// Origin into a value that matches nothing).
fn single_origin(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(ORIGIN).iter();
    let first = values.next()?;
    match values.next() {
        Some(_) => None,
        None => first.to_str().ok(),
    }
}

/// CSRF: browsers send Origin on every write; only the app's own origin may write.
pub fn assert_own_origin_on_write(
    method: &Method,
    headers: &HeaderMap,
    own_origin: &str,
) -> Result<(), ApiError> {
    if is_safe(method) || single_origin(headers) == Some(own_origin) {
        Ok(())
    } else {
        Err(ApiError::Forbidden)
    }
}

/// The Host names the loopback (as the WHATWG URL parser reads it, like Node's `new URL`).
fn is_loopback_host(host: &str) -> bool {
    url::Url::parse(&format!("http://{host}"))
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|name| LOOPBACK_NAMES.contains(&name.as_str()))
}

/// Local mode: loopback is not enough, the manager's browser runs every website's scripts. A
/// rebound DNS name shows in Host, a cross-site request in Origin (or Sec-Fetch-Site); only the
/// app's own origin (the Host it was reached on), or a client that sends no Origin, may act as
/// the manager. Another loopback port is another origin. A proxy header means the request did
/// not come from this machine's browser directly: refused.
pub fn is_own_loopback_request(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(HOST).and_then(|value| value.to_str().ok()) else {
        return false;
    };
    let origin_ok = match headers.get_all(ORIGIN).iter().count() {
        0 => true,
        _ => single_origin(headers) == Some(format!("http://{host}").as_str()),
    };
    let cross_site = headers
        .get_all("sec-fetch-site")
        .iter()
        .any(|value| value.as_bytes().eq_ignore_ascii_case(b"cross-site"));
    is_loopback_host(host)
        && !cross_site
        && origin_ok
        && !PROXY_HEADERS.iter().any(|name| headers.contains_key(*name))
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_static(value));
        }
        map
    }

    #[test]
    fn reads_the_session_cookie_like_nest() {
        let cases: [(&str, Option<&str>); 8] = [
            ("__Host-bosco_session=%+1", None),
            ("", None),
            ("a=1; __Host-bosco_session=tok%20en; b=2", Some("tok en")),
            (" __Host-bosco_session = abc ", Some("abc")),
            ("__Host-bosco_session=%E0%A4%A", None),
            ("__Host-bosco_session=%ZZ", None),
            (
                "__Host-bosco_session=first; __Host-bosco_session=second",
                Some("first"),
            ),
            ("x__Host-bosco_session=abc", None),
        ];
        for (cookie, expected) in cases {
            let map = headers(&[("cookie", cookie)]);
            assert_eq!(
                read_cookie(&map, SESSION_COOKIE).as_deref(),
                expected,
                "{cookie}"
            );
        }
        let split = headers(&[("cookie", "a=1"), ("cookie", "__Host-bosco_session=x")]);
        assert_eq!(read_cookie(&split, SESSION_COOKIE).as_deref(), Some("x"));
    }

    #[test]
    fn writes_need_the_own_origin() {
        let own = "http://localhost:3000";
        let ok = headers(&[("origin", "http://localhost:3000")]);
        let none = HeaderMap::new();
        let other = headers(&[("origin", "https://evil.example")]);
        let opaque = headers(&[("origin", "null")]);
        let twice = headers(&[
            ("origin", "http://localhost:3000"),
            ("origin", "http://localhost:3000"),
        ]);
        assert!(assert_own_origin_on_write(&Method::POST, &ok, own).is_ok());
        assert!(assert_own_origin_on_write(&Method::GET, &other, own).is_ok());
        assert!(assert_own_origin_on_write(&Method::HEAD, &none, own).is_ok());
        for (name, map) in [
            ("none", &none),
            ("other", &other),
            ("null", &opaque),
            ("twice", &twice),
        ] {
            for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
                assert_eq!(
                    assert_own_origin_on_write(&method, map, own),
                    Err(ApiError::Forbidden),
                    "{method} {name}"
                );
            }
        }
    }

    #[test]
    fn local_mode_accepts_only_the_own_loopback_origin() {
        let refused: [(&str, &[(&'static str, &'static str)]); 11] = [
            ("no host", &[]),
            ("rebound DNS name", &[("host", "evil.example:3000")]),
            (
                "other website",
                &[
                    ("host", "localhost:3000"),
                    ("origin", "https://evil.example"),
                ],
            ),
            (
                "sandboxed frame",
                &[("host", "localhost:3000"), ("origin", "null")],
            ),
            (
                "cross-site load",
                &[("host", "localhost:3000"), ("sec-fetch-site", "cross-site")],
            ),
            (
                "other port",
                &[
                    ("host", "localhost:3000"),
                    ("origin", "http://localhost:5173"),
                ],
            ),
            (
                "other name",
                &[
                    ("host", "localhost:3000"),
                    ("origin", "http://127.0.0.1:3000"),
                ],
            ),
            (
                "x-forwarded-for",
                &[
                    ("host", "localhost:3000"),
                    ("x-forwarded-for", "192.0.2.10"),
                ],
            ),
            (
                "forwarded",
                &[("host", "localhost:3000"), ("forwarded", "for=192.0.2.10")],
            ),
            (
                "via",
                &[("host", "localhost:3000"), ("via", "1.1 proxy.example")],
            ),
            ("lookalike", &[("host", "localhost.evil.example")]),
        ];
        for (name, pairs) in refused {
            assert!(!is_own_loopback_request(&headers(pairs)), "{name}");
        }
        let accepted: [&[(&'static str, &'static str)]; 5] = [
            &[
                ("host", "localhost:3000"),
                ("origin", "http://localhost:3000"),
            ],
            &[("host", "[::1]:3000"), ("origin", "http://[::1]:3000")],
            &[
                ("host", "127.0.0.1:3000"),
                ("origin", "http://127.0.0.1:3000"),
            ],
            &[("host", "127.0.0.1:3000")],
            &[("host", "LOCALHOST"), ("sec-fetch-site", "same-origin")],
        ];
        for pairs in accepted {
            assert!(is_own_loopback_request(&headers(pairs)), "{pairs:?}");
        }
    }
}
