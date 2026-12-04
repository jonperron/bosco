//! The OIDC issuer to trust (port of `apps/api/src/auth/test-issuer.ts`): Google, unless the
//! test-only `BOSCO_TEST_OIDC_ISSUER` names the stub issuer of the black-box suite. The override
//! is compiled only with the `test-issuer` cargo feature: a release build refuses the variable.

use std::collections::HashMap;

#[cfg(feature = "test-issuer")]
use url::{Host, Url};

/// Google's issuer, the only one an install signs in through.
pub const GOOGLE_ISSUER: &str = "https://accounts.google.com";

/// Test-only override, deliberately outside `.env.example` and the install guides.
pub const TEST_OIDC_ISSUER_KEY: &str = "BOSCO_TEST_OIDC_ISSUER";

/// Google, unless the override is set: then [`resolve_test_issuer`] decides.
pub fn resolve_oidc_issuer(
    vars: &HashMap<String, String>,
    google_auth_enabled: bool,
) -> Result<String, String> {
    let raw = vars
        .get(TEST_OIDC_ISSUER_KEY)
        .map_or("", |value| value.trim());
    if raw.is_empty() {
        return Ok(GOOGLE_ISSUER.to_owned());
    }
    resolve_test_issuer(raw, vars, google_auth_enabled)
}

/// Without the `test-issuer` feature the override does not exist: a set variable stops the
/// startup, so nobody believes the stub issuer is trusted.
#[cfg(not(feature = "test-issuer"))]
fn resolve_test_issuer(
    _raw: &str,
    _vars: &HashMap<String, String>,
    _google_auth_enabled: bool,
) -> Result<String, String> {
    Err(format!(
        "{TEST_OIDC_ISSUER_KEY} is set but this build does not support the test OIDC issuer \
         override (built without the test-issuer feature): remove it"
    ))
}

/// The override names a plain-HTTP issuer on a loopback IP literal with an explicit port.
/// Refused unless `NODE_ENV` is exactly `test` (an allow-list: the Docker image sets
/// `production`), and in local mode. Loopback only: whoever serves it already runs code on the
/// host.
#[cfg(feature = "test-issuer")]
fn resolve_test_issuer(
    raw: &str,
    vars: &HashMap<String, String>,
    google_auth_enabled: bool,
) -> Result<String, String> {
    if vars.get("NODE_ENV").map(String::as_str) != Some("test") {
        return Err(format!(
            "{TEST_OIDC_ISSUER_KEY} is for tests only: it needs NODE_ENV=test"
        ));
    }
    if !google_auth_enabled {
        return Err(format!(
            "{TEST_OIDC_ISSUER_KEY} is set but GOOGLE_AUTH_ENABLED is not true: remove it"
        ));
    }
    let refused =
        || format!("{TEST_OIDC_ISSUER_KEY} must be http://127.0.0.1:<port> or http://[::1]:<port>");
    let url = Url::parse(raw).map_err(|_| refused())?;
    let loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.octets() == [127, 0, 0, 1],
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    // WHATWG parsing, as Node's URL: a literal `:80` is dropped, so it counts as no port.
    let accepted = url.scheme() == "http"
        && loopback
        && url.port().is_some()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !accepted {
        return Err(refused());
    }
    Ok(url.origin().ascii_serialization())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(pairs: &[(&str, &str)], google: bool) -> Result<String, String> {
        let vars = pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect();
        resolve_oidc_issuer(&vars, google)
    }

    #[test]
    fn trusts_google_when_unset_or_blank() {
        assert_eq!(resolve(&[], true).unwrap(), GOOGLE_ISSUER);
        assert_eq!(resolve(&[], false).unwrap(), GOOGLE_ISSUER);
        assert_eq!(
            resolve(&[(TEST_OIDC_ISSUER_KEY, "  ")], false).unwrap(),
            GOOGLE_ISSUER
        );
    }

    #[cfg(not(feature = "test-issuer"))]
    #[test]
    fn refuses_any_set_override_without_the_feature() {
        for google in [true, false] {
            let error = resolve(
                &[
                    (TEST_OIDC_ISSUER_KEY, "http://127.0.0.1:4100"),
                    ("NODE_ENV", "test"),
                ],
                google,
            )
            .unwrap_err();
            assert!(
                error.contains("this build does not support"),
                "{google}: {error}"
            );
        }
    }

    #[cfg(feature = "test-issuer")]
    #[test]
    fn accepts_a_loopback_http_origin_in_test_and_google_mode() {
        for (raw, origin) in [
            ("http://127.0.0.1:4100", "http://127.0.0.1:4100"),
            ("http://127.0.0.1:4100/", "http://127.0.0.1:4100"),
            (" http://[::1]:4100 ", "http://[::1]:4100"),
        ] {
            let got = resolve(&[(TEST_OIDC_ISSUER_KEY, raw), ("NODE_ENV", "test")], true);
            assert_eq!(got.unwrap(), origin, "{raw}");
        }
    }

    #[cfg(feature = "test-issuer")]
    #[test]
    fn refuses_without_node_env_test() {
        for env in [None, Some("production"), Some("development"), Some("Test")] {
            let mut pairs = vec![(TEST_OIDC_ISSUER_KEY, "http://127.0.0.1:4100")];
            if let Some(env) = env {
                pairs.push(("NODE_ENV", env));
            }
            let error = resolve(&pairs, true).unwrap_err();
            assert!(error.contains("NODE_ENV=test"), "{env:?}: {error}");
        }
    }

    #[cfg(feature = "test-issuer")]
    #[test]
    fn refuses_in_local_mode() {
        let pairs = [
            (TEST_OIDC_ISSUER_KEY, "http://127.0.0.1:4100"),
            ("NODE_ENV", "test"),
        ];
        assert!(
            resolve(&pairs, false)
                .unwrap_err()
                .contains("GOOGLE_AUTH_ENABLED")
        );
    }

    #[cfg(feature = "test-issuer")]
    #[test]
    fn refuses_anything_but_a_loopback_http_origin_with_a_port() {
        for raw in [
            "https://127.0.0.1:4100",
            "http://localhost:4100",
            "http://127.0.0.2:4100",
            "http://10.0.0.1:4100",
            "http://127.0.0.1",
            "http://127.0.0.1:80",
            "http://127.0.0.1:4100/issuer",
            "http://127.0.0.1:4100/?a=b",
            "http://127.0.0.1:4100/#x",
            "http://user:pass@127.0.0.1:4100",
            "http://[::ffff:127.0.0.1]:4100",
            "not a url",
        ] {
            let got = resolve(&[(TEST_OIDC_ISSUER_KEY, raw), ("NODE_ENV", "test")], true);
            assert!(got.unwrap_err().contains("must be http://"), "{raw}");
        }
    }
}
