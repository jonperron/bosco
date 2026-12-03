//! The OpenID Connect exchange with the issuer (port of the `openid-client` calls of
//! `AuthService`): discovery, the authorization URL (PKCE S256, state, nonce), the code grant
//! and the ID token checks. `openidconnect` does discovery, the URL, the JWKS and the
//! signature; the claims are checked here on the raw JSON, because its typed claims reject a
//! token whose `email_verified` or `name` has an unexpected type, where Nest denies it or
//! falls back to the email.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openidconnect::core::{
    CoreAuthPrompt, CoreAuthenticationFlow, CoreClient, CoreJsonWebKey, CoreJsonWebKeySet,
    CoreJwsSigningAlgorithm, CoreProviderMetadata,
};
use openidconnect::reqwest;
use openidconnect::{
    ClientId, ClientSecret, CsrfToken, IssuerUrl, JsonWebKey, Nonce, PkceCodeChallenge,
    RedirectUrl, Scope,
};
use serde_json::{Map, Value};
use tokio::sync::Mutex;

use super::web::LoginTransaction;

/// Each request to the issuer (discovery, JWKS, token) gives up after this: a stalled
/// identity provider fails the sign-in instead of holding the request.
const ISSUER_TIMEOUT: Duration = Duration::from_secs(10);
const ISSUER_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// An unknown `kid` refetches the JWKS (Google rotates its keys), at most this often.
const JWKS_REFETCH_INTERVAL: Duration = Duration::from_secs(60);
/// Keys older than this are refetched at the next sign-in, like `openid-client`'s JWKS cache.
const JWKS_MAX_AGE: Duration = Duration::from_secs(10 * 60);
/// `openid-client`'s default clock tolerance for `exp`, `nbf` and `iat`.
const CLOCK_TOLERANCE_SECONDS: i64 = 30;
/// Same length as `openid-client`'s `randomState`, `randomNonce`, `randomPKCECodeVerifier`.
const RANDOM_BYTES: u32 = 32;

/// Google's answers to `prompt=none` that only mean "the manager must act": not a failure.
const SILENT_SIGN_IN_ERRORS: [&str; 4] = [
    "login_required",
    "interaction_required",
    "consent_required",
    "account_selection_required",
];

/// The install's Google client.
pub struct ClientSettings {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// `{PUBLIC_URL}/api/auth/callback`, the registered redirect URI.
    pub redirect_uri: String,
    pub workspace_domain: String,
}

/// Why the exchange gave no verified claims. The name is logged; never a message, which may
/// quote tokens or claims.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OidcFailure {
    /// A silent sign-in Google answered with "the manager must act".
    SilentRefused,
    Discovery,
    Configuration,
    CallbackParameters,
    AuthorizationError,
    TokenRequest,
    TokenResponse,
    IdTokenFormat,
    IdTokenSignature,
    IdTokenClaims,
}

struct Discovered {
    metadata: CoreProviderMetadata,
    jwks: CoreJsonWebKeySet,
    jwks_fetched: Instant,
}

/// The issuer, discovered at the first login and cached once that succeeds; a failure is
/// retried at the next login, so the issuer may also start after the server.
pub struct Provider {
    settings: ClientSettings,
    http: reqwest::Client,
    discovered: Mutex<Option<Discovered>>,
}

impl Provider {
    pub fn new(settings: ClientSettings) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            // openidconnect's advice: following redirects would open SSRF holes.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(ISSUER_TIMEOUT)
            .connect_timeout(ISSUER_CONNECT_TIMEOUT)
            // Plain HTTP only for the test-only stub issuer (loopback, checked at startup).
            .https_only(settings.issuer.starts_with("https://"))
            .build()?;
        Ok(Self {
            settings,
            http,
            discovered: Mutex::new(None),
        })
    }

    /// The URL to send the browser to, and the secrets to keep until the callback.
    pub async fn start_login(
        &self,
        silent: bool,
    ) -> Result<(String, LoginTransaction), OidcFailure> {
        let metadata = self.metadata().await?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(self.settings.client_id.clone()),
            Some(ClientSecret::new(self.settings.client_secret.clone())),
        )
        .set_redirect_uri(
            RedirectUrl::new(self.settings.redirect_uri.clone())
                .map_err(|_| OidcFailure::Configuration)?,
        );
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256_len(RANDOM_BYTES);
        let state = CsrfToken::new_random_len(RANDOM_BYTES);
        let nonce = Nonce::new_random_len(RANDOM_BYTES);
        let transaction = LoginTransaction {
            state: state.secret().clone(),
            nonce: nonce.secret().clone(),
            code_verifier: verifier.secret().clone(),
            silent,
        };
        let mut request = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                move || state,
                move || nonce,
            )
            .add_scope(Scope::new("email".to_owned()))
            .add_scope(Scope::new("profile".to_owned()))
            .set_pkce_challenge(challenge)
            // A hint for Google's account chooser only; the hd claim is what is enforced.
            .add_extra_param("hd", self.settings.workspace_domain.clone());
        if silent {
            request = request.add_prompt(CoreAuthPrompt::None);
        }
        let (url, _, _) = request.url();
        Ok((url.to_string(), transaction))
    }

    /// Checks the callback parameters against the transaction, exchanges the code with the
    /// PKCE verifier and checks the ID token (signature, issuer, audience, expiry, nonce).
    /// Returns its claims, not yet checked for the company domain.
    pub async fn finish_login(
        &self,
        query: &str,
        transaction: &LoginTransaction,
    ) -> Result<Map<String, Value>, OidcFailure> {
        let metadata = self.metadata().await?;
        let code = authorization_code(query, metadata.issuer().as_str(), transaction)?;
        let token_url = metadata
            .token_endpoint()
            .ok_or(OidcFailure::Configuration)?;
        let response = self
            .http
            .post(token_url.url().clone())
            .header(reqwest::header::ACCEPT, "application/json")
            // client_secret_post, as openid-client does with a client secret.
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                // The registered URI, not one rebuilt from the request path.
                ("redirect_uri", self.settings.redirect_uri.as_str()),
                ("code_verifier", transaction.code_verifier.as_str()),
                ("client_id", self.settings.client_id.as_str()),
                ("client_secret", self.settings.client_secret.as_str()),
            ])
            .send()
            .await
            .map_err(|_| OidcFailure::TokenRequest)?;
        if !response.status().is_success() {
            return Err(OidcFailure::TokenRequest);
        }
        let body = response
            .bytes()
            .await
            .map_err(|_| OidcFailure::TokenRequest)?;
        let tokens: Value =
            serde_json::from_slice(&body).map_err(|_| OidcFailure::TokenResponse)?;
        let id_token = tokens
            .get("id_token")
            .and_then(Value::as_str)
            .ok_or(OidcFailure::TokenResponse)?;
        let (signing_input, signature, kid, claims) = split_id_token(id_token)?;
        self.verify_signature(signing_input.as_bytes(), &signature, kid.as_deref())
            .await?;
        check_claims(
            &claims,
            metadata.issuer().as_str(),
            &self.settings.client_id,
            &transaction.nonce,
            unix_now().ok_or(OidcFailure::IdTokenClaims)?,
        )?;
        Ok(claims)
    }

    /// The cached metadata, or a new discovery. The lock is never held across a request to
    /// the issuer: while it stalls, each login waits for its own bounded request only.
    async fn metadata(&self) -> Result<CoreProviderMetadata, OidcFailure> {
        if let Some(current) = self.discovered.lock().await.as_ref() {
            return Ok(current.metadata.clone());
        }
        let issuer =
            IssuerUrl::new(self.settings.issuer.clone()).map_err(|_| OidcFailure::Configuration)?;
        let metadata = CoreProviderMetadata::discover_async(issuer, &self.http)
            .await
            .map_err(|_| {
                tracing::error!("OIDC discovery failed");
                OidcFailure::Discovery
            })?;
        let mut discovered = self.discovered.lock().await;
        // Another login may have stored a discovery meanwhile: keep the first one.
        let current = discovered.get_or_insert_with(|| Discovered {
            jwks: metadata.jwks().clone(),
            metadata,
            jwks_fetched: Instant::now(),
        });
        Ok(current.metadata.clone())
    }

    /// RS256 against the issuer's JWKS. The JWKS is refetched when the token names an unknown
    /// `kid` (at most once a minute), and when it is older than `JWKS_MAX_AGE`, so a key the
    /// issuer withdrew stops being trusted. The lock is not held during the refetch.
    async fn verify_signature(
        &self,
        message: &[u8],
        signature: &[u8],
        kid: Option<&str>,
    ) -> Result<(), OidcFailure> {
        let (mut jwks, refetch_from) = {
            let guard = self.discovered.lock().await;
            let discovered = guard.as_ref().ok_or(OidcFailure::Discovery)?;
            let age = discovered.jwks_fetched.elapsed();
            let unknown = select_key(&discovered.jwks, kid).is_none();
            let stale = (unknown && age >= JWKS_REFETCH_INTERVAL) || age >= JWKS_MAX_AGE;
            let uri = stale.then(|| discovered.metadata.jwks_uri().clone());
            (discovered.jwks.clone(), uri)
        };
        if let Some(uri) = refetch_from {
            match CoreJsonWebKeySet::fetch_async(&uri, &self.http).await {
                Ok(fetched) => {
                    if let Some(discovered) = self.discovered.lock().await.as_mut() {
                        discovered.jwks = fetched.clone();
                        discovered.jwks_fetched = Instant::now();
                    }
                    jwks = fetched;
                }
                // The keys in hand still verify; the next sign-in tries the refetch again.
                Err(_) => tracing::warn!("OIDC JWKS refetch failed"),
            }
        }
        let key = select_key(&jwks, kid).ok_or(OidcFailure::IdTokenSignature)?;
        key.verify_signature(
            &CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            message,
            signature,
        )
        .map_err(|_| OidcFailure::IdTokenSignature)
    }
}

/// The silent-sign-in refusals (`SilentRefused`) need the state to have matched first, so a
/// forged callback cannot use them.
pub fn is_silent_refusal(error: &str) -> bool {
    SILENT_SIGN_IN_ERRORS.contains(&error)
}

/// The authorization response checks of `openid-client`, in its order: one value per
/// parameter, `iss` if sent, the state, then an `error`, then the code.
fn authorization_code(
    query: &str,
    issuer: &str,
    transaction: &LoginTransaction,
) -> Result<String, OidcFailure> {
    let mut parameters = std::collections::HashMap::new();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if parameters.insert(key, value).is_some() {
            return Err(OidcFailure::CallbackParameters);
        }
    }
    let get = |key: &str| parameters.get(key).map(|value| value.as_ref());
    if get("iss").is_some_and(|iss| iss != issuer) || get("state") != Some(&transaction.state) {
        return Err(OidcFailure::CallbackParameters);
    }
    if let Some(error) = get("error") {
        return Err(if transaction.silent && is_silent_refusal(error) {
            OidcFailure::SilentRefused
        } else {
            OidcFailure::AuthorizationError
        });
    }
    match get("code") {
        Some(code) if !code.is_empty() => Ok(code.to_owned()),
        _ => Err(OidcFailure::CallbackParameters),
    }
}

type SplitToken = (String, Vec<u8>, Option<String>, Map<String, Value>);

/// A compact JWS: signing input, signature, `kid`, payload. Only RS256 is accepted (the
/// `id_token_signed_response_alg` default), and no `crit` extension.
fn split_id_token(token: &str) -> Result<SplitToken, OidcFailure> {
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(OidcFailure::IdTokenFormat);
    };
    let decode_json = |part: &str| -> Result<Map<String, Value>, OidcFailure> {
        let bytes = URL_SAFE_NO_PAD
            .decode(part)
            .map_err(|_| OidcFailure::IdTokenFormat)?;
        serde_json::from_slice(&bytes).map_err(|_| OidcFailure::IdTokenFormat)
    };
    let header_fields = decode_json(header)?;
    if header_fields.get("alg").and_then(Value::as_str) != Some("RS256")
        || header_fields.contains_key("crit")
    {
        return Err(OidcFailure::IdTokenSignature);
    }
    let kid = match header_fields.get("kid") {
        None => None,
        Some(Value::String(kid)) => Some(kid.clone()),
        Some(_) => return Err(OidcFailure::IdTokenFormat),
    };
    let signature = URL_SAFE_NO_PAD
        .decode(signature)
        .map_err(|_| OidcFailure::IdTokenFormat)?;
    Ok((
        format!("{header}.{payload}"),
        signature,
        kid,
        decode_json(payload)?,
    ))
}

/// The key the token names, or the only signing RSA key when it names none.
fn select_key<'k>(jwks: &'k CoreJsonWebKeySet, kid: Option<&str>) -> Option<&'k CoreJsonWebKey> {
    let mut candidates = jwks.keys().iter().filter(|key| {
        let usable = key.key_use().is_none_or(|key_use| {
            matches!(key_use, openidconnect::core::CoreJsonWebKeyUse::Signature)
        });
        let named = kid.is_none_or(|kid| key.key_id().is_some_and(|id| id.as_str() == kid));
        usable && named
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

/// `None` when the clock reads before 1970: the claim checks then fail rather than pass.
fn unix_now() -> Option<i64> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_secs()).ok()
}

/// The ID token claim checks of `openid-client`: issuer, audience (and `azp`), expiry,
/// `nbf`, `iat`, subject and nonce.
fn check_claims(
    claims: &Map<String, Value>,
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: i64,
) -> Result<(), OidcFailure> {
    let text = |key: &str| claims.get(key).and_then(Value::as_str);
    let number = |key: &str| claims.get(key).and_then(Value::as_f64);
    let audience_ok = match claims.get("aud") {
        Some(Value::String(audience)) => audience == client_id,
        Some(Value::Array(audiences)) => {
            audiences.iter().any(|audience| audience == client_id)
                && (audiences.len() == 1 || text("azp").is_some())
        }
        _ => false,
    };
    #[allow(clippy::cast_precision_loss)]
    let (now_early, now_late) = (
        (now - CLOCK_TOLERANCE_SECONDS) as f64,
        (now + CLOCK_TOLERANCE_SECONDS) as f64,
    );
    let valid = text("iss") == Some(issuer)
        && audience_ok
        && claims.get("azp").is_none_or(|azp| azp == client_id)
        && number("exp").is_some_and(|exp| exp > now_early)
        && number("iat").is_some()
        && claims
            .get("nbf")
            .is_none_or(|nbf| nbf.as_f64().is_some_and(|nbf| nbf <= now_late))
        && text("sub").is_some_and(|sub| !sub.is_empty())
        && text("nonce") == Some(nonce);
    if valid {
        Ok(())
    } else {
        Err(OidcFailure::IdTokenClaims)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn transaction(silent: bool) -> LoginTransaction {
        LoginTransaction {
            state: "the-state".into(),
            nonce: "the-nonce".into(),
            code_verifier: "v".into(),
            silent,
        }
    }

    fn claims(overrides: Value) -> Map<String, Value> {
        let mut base = json!({
            "iss": "http://127.0.0.1:4100", "aud": "client", "sub": "s", "nonce": "the-nonce",
            "iat": NOW - 5, "exp": NOW + 300,
        });
        for (key, value) in overrides.as_object().unwrap() {
            if value.is_null() {
                base.as_object_mut().unwrap().remove(key);
            } else {
                base[key] = value.clone();
            }
        }
        base.as_object().unwrap().clone()
    }

    fn check(overrides: Value) -> Result<(), OidcFailure> {
        check_claims(
            &claims(overrides),
            "http://127.0.0.1:4100",
            "client",
            "the-nonce",
            NOW,
        )
    }

    #[test]
    fn accepts_a_valid_token_and_the_clock_tolerance() {
        assert_eq!(check(json!({})), Ok(()));
        assert_eq!(
            check(json!({"exp": NOW - 29})),
            Ok(()),
            "expired within tolerance"
        );
        assert_eq!(check(json!({"aud": ["client"]})), Ok(()));
        assert_eq!(
            check(json!({"aud": ["client", "x"], "azp": "client"})),
            Ok(())
        );
        assert_eq!(check(json!({"nbf": NOW + 30})), Ok(()));
    }

    #[test]
    fn refuses_each_broken_claim() {
        for overrides in [
            json!({"iss": "https://accounts.google.com"}),
            json!({"aud": "another-client"}),
            json!({"aud": ["another-client"]}),
            json!({"aud": ["client", "x"]}),
            json!({"azp": "x"}),
            json!({"aud": null}),
            json!({"exp": NOW - 120}),
            json!({"exp": "later"}),
            json!({"exp": null}),
            json!({"iat": null}),
            json!({"nbf": NOW + 31}),
            json!({"sub": null}),
            json!({"sub": ""}),
            json!({"nonce": "not-the-nonce"}),
            json!({"nonce": null}),
        ] {
            assert_eq!(
                check(overrides.clone()),
                Err(OidcFailure::IdTokenClaims),
                "{overrides}"
            );
        }
    }

    #[test]
    fn the_callback_needs_the_state_before_anything_else() {
        let code = |query: &str, silent| {
            authorization_code(query, "http://127.0.0.1:4100", &transaction(silent))
        };
        assert_eq!(code("code=c&state=the-state", false), Ok("c".to_owned()));
        assert_eq!(
            code(
                "code=c&state=the-state&iss=http%3A%2F%2F127.0.0.1%3A4100",
                false
            ),
            Ok("c".to_owned())
        );
        for query in [
            "code=c&state=other",
            "code=c",
            "code=c&state=the-state&state=the-state",
            "code=c&state=the-state&iss=https%3A%2F%2Fevil.test",
            "state=the-state",
            "code=&state=the-state",
            "error=login_required&state=other",
        ] {
            assert_eq!(
                code(query, true),
                Err(OidcFailure::CallbackParameters),
                "{query}"
            );
        }
        assert_eq!(
            code("error=login_required&state=the-state", true),
            Err(OidcFailure::SilentRefused)
        );
        assert_eq!(
            code("error=login_required&state=the-state", false),
            Err(OidcFailure::AuthorizationError)
        );
        assert_eq!(
            code("error=access_denied&state=the-state", true),
            Err(OidcFailure::AuthorizationError)
        );
    }

    #[test]
    fn only_rs256_compact_tokens_split() {
        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let payload = part(json!({"sub": "s"}));
        let good = format!(
            "{}.{payload}.c2ln",
            part(json!({"alg": "RS256", "kid": "k"}))
        );
        let (input, signature, kid, claims) = split_id_token(&good).unwrap();
        assert!(input.ends_with(&payload));
        assert_eq!((signature, kid.as_deref()), (b"sig".to_vec(), Some("k")));
        assert_eq!(claims["sub"], "s");
        for header in [
            json!({"alg": "none"}),
            json!({"alg": "HS256"}),
            json!({"alg": "RS256", "crit": ["x"]}),
        ] {
            let token = format!("{}.{payload}.c2ln", part(header.clone()));
            assert_eq!(
                split_id_token(&token).unwrap_err(),
                OidcFailure::IdTokenSignature,
                "{header}"
            );
        }
        assert_eq!(
            split_id_token("a.b").unwrap_err(),
            OidcFailure::IdTokenFormat
        );
        assert_eq!(
            split_id_token("a.b.c.d").unwrap_err(),
            OidcFailure::IdTokenFormat
        );
    }
}
