//! What the sign-in routes put on the wire as Express does: cookies, the login transaction
//! cookie's content, the redirects, and the display-name rule of the people DTOs.

use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use axum::http::header::{CONTENT_TYPE, LOCATION, SET_COOKIE, VARY};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use percent_encoding::percent_decode_str;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// __Host-: Secure, path /, no Domain, so a sibling subdomain cannot plant or overwrite them.
pub const SESSION_COOKIE: &str = "__Host-bosco_session";
pub const TRANSACTION_COOKIE: &str = "__Host-bosco_oidc";

/// Node's base64url decoder takes the value with or without padding.
const LENIENT_URL_SAFE: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// One-time secrets of a login in progress, kept in a short-lived cookie until the callback.
/// Field names and order are Nest's, so a login started on one server ends on the other.
// No Debug outside tests: it holds the state, the nonce and the PKCE verifier.
#[derive(Serialize)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
#[serde(rename_all = "camelCase")]
pub struct LoginTransaction {
    pub state: String,
    pub nonce: String,
    pub code_verifier: String,
    /// Started with `prompt=none`: the web app re-signing a manager in after expiry.
    pub silent: bool,
}

/// The cookie as Nest reads it: any extra field ignored, `silent` true only when it is `true`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTransaction {
    state: Value,
    nonce: Value,
    code_verifier: Value,
    #[serde(default)]
    silent: Value,
}

impl LoginTransaction {
    /// The cookie value: base64url of the JSON, no padding.
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        Ok(URL_SAFE_NO_PAD.encode(serde_json::to_vec(self)?))
    }

    /// `None` when the cookie is missing, not base64url JSON, or lacks a string field.
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        let bytes = LENIENT_URL_SAFE.decode(raw?).ok()?;
        let value: RawTransaction = serde_json::from_slice(&bytes).ok()?;
        let text = |field: Value| match field {
            Value::String(text) => Some(text),
            _ => None,
        };
        Some(Self {
            state: text(value.state)?,
            nonce: text(value.nonce)?,
            code_verifier: text(value.code_verifier)?,
            // A cookie set before silent sign-in existed has no flag: a normal sign-in.
            silent: value.silent == Value::Bool(true),
        })
    }
}

/// The value of one cookie of the request, as Nest's `readCookie`: the first pair with that
/// name, percent-decoded; `None` if absent or not decodable.
pub fn read_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let joined = headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join("; ");
    let raw = joined.split(';').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key.trim() == name).then(|| value.trim().to_owned())
    })?;
    decode_uri_component(&raw)
}

/// JavaScript's `decodeURIComponent`: a malformed escape or invalid UTF-8 is an error.
fn decode_uri_component(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let malformed = bytes.iter().enumerate().any(|(index, byte)| {
        *byte == b'%'
            && !bytes
                .get(index + 1..index + 3)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
    });
    if malformed {
        return None;
    }
    percent_decode_str(raw)
        .decode_utf8()
        .ok()
        .map(|text| text.into_owned())
}

/// `Set-Cookie` as Express's `res.cookie` writes it with Nest's options (`COOKIE_BASE`).
pub fn set_cookie(name: &str, value: &str, max_age_seconds: u32) -> String {
    let expires = SystemTime::now() + Duration::from_secs(u64::from(max_age_seconds));
    format!(
        "{name}={value}; Max-Age={max_age_seconds}; Path=/; Expires={}; HttpOnly; Secure; \
         SameSite=Lax",
        httpdate::fmt_http_date(expires),
    )
}

/// `Set-Cookie` as Express's `res.clearCookie` writes it.
pub fn clear_cookie(name: &str) -> String {
    format!(
        "{name}=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; Secure; SameSite=Lax"
    )
}

/// Express's `res.redirect(302, url)`, with the given cookies.
pub fn redirect(location: &str, cookies: &[String]) -> Response {
    let mut response = (
        StatusCode::FOUND,
        [
            (CONTENT_TYPE, "text/plain; charset=utf-8"),
            (VARY, "Accept"),
        ],
        format!("Found. Redirecting to {location}"),
    )
        .into_response();
    let headers = response.headers_mut();
    match HeaderValue::from_str(location) {
        Ok(value) => {
            headers.insert(LOCATION, value);
        }
        // Unreachable with the URLs built here; never a redirect without a target.
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
    for cookie in cookies {
        match HeaderValue::from_str(cookie) {
            Ok(value) => {
                headers.append(SET_COOKIE, value);
            }
            // Unreachable with the base64url and hex values set here; never a sign-in
            // redirect that silently lacks its session cookie.
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
    response
}

const DISPLAY_NAME_MAX_LENGTH: usize = 200;

// Control and format characters (bidi marks and overrides, zero-width and tag characters) and
// line separators would make a name display misleadingly. ZWJ and ZWNJ stay allowed.
static NO_CONTROL_CHARACTER: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r"^(?:[^\p{Cc}\p{Cf}\p{Zl}\p{Zp}]|[\x{200c}\x{200d}])*$"));
// A name of only joiners, blank symbols or marks would display as empty.
static HAS_LETTER_OR_NUMBER: LazyLock<Result<Regex, regex::Error>> =
    LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]"));

/// What JavaScript's `String.prototype.trim` removes.
fn is_js_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{9}' | '\u{a}' | '\u{b}' | '\u{c}' | '\u{d}' | '\u{feff}' | '\u{2028}' | '\u{2029}'
    ) || (character != '\u{85}' && character.is_whitespace())
}

/// The person-name rule of the people DTOs (`toDisplayName`): the trimmed name, or `None`
/// when it is not a string or breaks the rule.
pub fn to_display_name(value: Option<&Value>) -> Option<String> {
    let name = value?.as_str()?.trim_matches(is_js_whitespace);
    // validator's isLength: code points, variation selectors not counted.
    let length = name
        .chars()
        .filter(|character| !matches!(character, '\u{fe0e}' | '\u{fe0f}'))
        .count();
    let matches = |pattern: &LazyLock<Result<Regex, regex::Error>>| {
        pattern.as_ref().is_ok_and(|pattern| pattern.is_match(name))
    };
    let valid = !name.is_empty()
        && length <= DISPLAY_NAME_MAX_LENGTH
        && matches(&NO_CONTROL_CHARACTER)
        && matches(&HAS_LETTER_OR_NUMBER);
    valid.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_transaction_round_trips_in_nest_s_format() {
        let transaction = LoginTransaction {
            state: "s".into(),
            nonce: "n".into(),
            code_verifier: "v".into(),
            silent: true,
        };
        let encoded = transaction.encode().unwrap();
        let json = URL_SAFE_NO_PAD.decode(&encoded).unwrap();
        assert_eq!(
            String::from_utf8(json).unwrap(),
            r#"{"state":"s","nonce":"n","codeVerifier":"v","silent":true}"#
        );
        assert_eq!(LoginTransaction::parse(Some(&encoded)), Some(transaction));
    }

    #[test]
    fn a_transaction_parses_as_nest_reads_it() {
        let encode =
            |value: Value| base64::engine::general_purpose::URL_SAFE.encode(value.to_string());
        let old = LoginTransaction::parse(Some(&encode(
            json!({"state": "s", "nonce": "n", "codeVerifier": "v", "extra": 1}),
        )));
        assert_eq!(
            old.map(|parsed| parsed.silent),
            Some(false),
            "no flag, padded"
        );
        let truthy = encode(json!({"state": "s", "nonce": "n", "codeVerifier": "v", "silent": 1}));
        assert_eq!(
            LoginTransaction::parse(Some(&truthy)).map(|t| t.silent),
            Some(false)
        );
        for bad in [
            "not-base64-json".to_owned(),
            encode(json!({"state": 1})),
            encode(json!({"state": "s", "nonce": "n"})),
            encode(json!(["s"])),
            encode(json!(null)),
        ] {
            assert_eq!(LoginTransaction::parse(Some(&bad)), None, "{bad}");
        }
        assert_eq!(LoginTransaction::parse(None), None);
    }

    #[test]
    fn read_cookie_finds_the_first_pair_and_decodes_it() {
        let mut headers = HeaderMap::new();
        headers.append("cookie", HeaderValue::from_static("a=1; b=x%20y; b=2"));
        headers.append("cookie", HeaderValue::from_static("c=3"));
        assert_eq!(read_cookie(&headers, "b").as_deref(), Some("x y"));
        assert_eq!(read_cookie(&headers, "c").as_deref(), Some("3"));
        assert_eq!(read_cookie(&headers, "d"), None);
        headers.insert("cookie", HeaderValue::from_static("b=%zz; c=%c3"));
        assert_eq!(read_cookie(&headers, "b"), None, "malformed escape");
        assert_eq!(read_cookie(&headers, "c"), None, "invalid UTF-8");
    }

    #[test]
    fn cookies_carry_express_s_attributes() {
        let set = set_cookie(TRANSACTION_COOKIE, "v", 600);
        assert!(set.starts_with("__Host-bosco_oidc=v; Max-Age=600; Path=/; Expires="));
        assert!(
            set.ends_with(" GMT; HttpOnly; Secure; SameSite=Lax"),
            "{set}"
        );
        assert_eq!(
            clear_cookie(SESSION_COOKIE),
            "__Host-bosco_session=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; HttpOnly; \
             Secure; SameSite=Lax"
        );
    }

    #[test]
    fn display_names_follow_the_people_rule() {
        let name = |value: Value| to_display_name(Some(&value));
        assert_eq!(
            name(json!("  Manager\u{200d}One  ")).as_deref(),
            Some("Manager\u{200d}One")
        );
        assert_eq!(name(json!("\u{feff}Ana\u{3000}")).as_deref(), Some("Ana"));
        assert_eq!(name(json!("M".repeat(200))).map(|n| n.len()), Some(200));
        for bad in [
            json!("Manager\u{202e}enO"),
            json!("Manager\u{200b}One"),
            json!("Manager\nOne"),
            json!("   "),
            json!("\u{200d}-\u{200d}"),
            json!("M".repeat(201)),
            json!("\u{85}Ana"),
            json!(42),
        ] {
            assert_eq!(name(bad.clone()), None, "{bad}");
        }
        assert_eq!(to_display_name(None), None);
    }
}
