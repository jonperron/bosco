//! Tokens for a module's public routes ([`super::Module::public_routes`]): the link a person
//! gets (for example by mail) carries the token in its fragment (`PUBLIC_URL/s#<token>`, never
//! sent to a server), and the page posts it in the request body; the module stores only its
//! SHA-256 and looks a request up by that hash, so a database read leaks no usable link and the
//! lookup compares no secret byte by byte (no timing oracle on the token).
//!
//! An unknown, malformed, expired or already used token must all answer the same
//! [`HttpError::NotFound`](super::http::HttpError::NotFound): a caller cannot tell them apart.

use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

/// Random bytes in a token: 256 bits, out of reach of guessing.
const TOKEN_BYTES: usize = 32;
/// Length of the base64url form of [`TOKEN_BYTES`], without padding.
const LINK_LENGTH: usize = 43;

/// The OS random generator failed: no token was made.
#[derive(Debug, thiserror::Error)]
#[error("the OS random generator failed")]
pub struct PublicTokenError(#[source] getrandom::Error);

impl From<PublicTokenError> for super::ModuleError {
    fn from(error: PublicTokenError) -> Self {
        Self::Other(error.to_string())
    }
}

/// What a module stores for a token and looks it up by: the SHA-256 of its random bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicTokenHash([u8; 32]);

impl PublicTokenHash {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The hash of the token a link carries; `None` for anything this helper did not make (not
    /// 43 base64url characters): answer it the same 404 as an unknown token.
    pub fn of_link(link: &str) -> Option<Self> {
        if link.len() != LINK_LENGTH {
            return None;
        }
        // The default engine refuses non-canonical trailing bits: one token, one spelling.
        let bytes = URL_SAFE_NO_PAD.decode(link).ok()?;
        Some(Self::of_bytes(&bytes))
    }

    /// The hash of the bearer token in `headers` (`Authorization: Bearer <token>`, for an
    /// ingest route, [`super::Module::ingest_routes`]); `None` for a missing header, several
    /// `Authorization` headers, another scheme or a token this helper did not make: answer it
    /// the same 401 as an unknown or revoked token. The scheme ignores case (RFC 7235); exactly one
    /// space before the token (stricter than RFC 6750's `1*SP`: one spelling per token).
    pub fn of_bearer(headers: &HeaderMap) -> Option<Self> {
        let mut values = headers.get_all(AUTHORIZATION).iter();
        let value = values.next()?.to_str().ok()?;
        if values.next().is_some() {
            return None;
        }
        let (scheme, token) = value.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return None;
        }
        Self::of_link(token)
    }

    fn of_bytes(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

/// What the core hands an ingest handler ([`super::Module::ingest_routes`]) as an
/// `axum::Extension`: the hash of the request's bearer token. Its own type, so a handler cannot
/// take a link token's hash for a CI credential by accident; look it up among ingest tokens only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IngestBearer(pub PublicTokenHash);

/// A fresh token: `link` goes into the URL once (it is never stored), `hash` into the module's
/// table. No `Debug`, so the link cannot end up in a log by accident.
pub struct PublicToken {
    pub link: String,
    pub hash: PublicTokenHash,
}

impl PublicToken {
    /// 32 bytes from the OS random generator, base64url without padding (43 characters).
    pub fn generate() -> Result<Self, PublicTokenError> {
        let mut bytes = [0u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(PublicTokenError)?;
        Ok(Self {
            link: URL_SAFE_NO_PAD.encode(bytes),
            hash: PublicTokenHash::of_bytes(&bytes),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_link_hashes_back_to_its_hash() {
        let token = PublicToken::generate().unwrap();
        assert_eq!(token.link.len(), LINK_LENGTH, "43 characters");
        assert!(
            token
                .link
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "base64url only: {}",
            token.link
        );
        assert_eq!(PublicTokenHash::of_link(&token.link), Some(token.hash));
        assert_ne!(
            PublicToken::generate().unwrap().hash,
            token.hash,
            "two tokens differ"
        );
    }

    #[test]
    fn the_hash_is_the_sha256_of_the_random_bytes() {
        // Bytes 0..32, so a stored hash can be checked by hand.
        let link = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
        let bytes: Vec<u8> = (0u8..32).collect();
        let expected: [u8; 32] = Sha256::digest(&bytes).into();
        assert_eq!(
            PublicTokenHash::of_link(link).unwrap().as_bytes(),
            &expected
        );
    }

    #[test]
    fn refuses_what_it_did_not_make() {
        let valid = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
        for (case, link) in [
            ("empty", String::new()),
            ("one short", valid[..42].to_owned()),
            ("one long", format!("{valid}A")),
            ("padded", format!("{valid}=")),
            ("standard alphabet", format!("{}+", &valid[..42])),
            // '8' (index 60) ends the valid link; '9' (61) sets a trailing bit.
            ("non-canonical trailing bits", format!("{}9", &valid[..42])),
        ] {
            assert_eq!(PublicTokenHash::of_link(&link), None, "{case}: {link}");
        }
        assert_ne!(
            PublicTokenHash::of_link(&valid.to_ascii_lowercase()),
            PublicTokenHash::of_link(valid),
            "case matters: a lowercased link is another token"
        );
    }

    #[test]
    fn reads_a_bearer_token_and_refuses_anything_else() {
        let valid = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
        let headers = |values: &[&str]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(AUTHORIZATION, value.parse().unwrap());
            }
            headers
        };
        let expected = PublicTokenHash::of_link(valid);
        assert!(expected.is_some(), "the valid link parses");
        for value in [format!("Bearer {valid}"), format!("bearer {valid}")] {
            assert_eq!(
                PublicTokenHash::of_bearer(&headers(&[&value])),
                expected,
                "{value}"
            );
        }
        for (case, values) in [
            ("missing", vec![]),
            ("no scheme", vec![valid.to_owned()]),
            ("basic", vec![format!("Basic {valid}")]),
            ("two spaces", vec![format!("Bearer  {valid}")]),
            ("trailing space", vec![format!("Bearer {valid} ")]),
            ("short", vec![format!("Bearer {}", &valid[..42])]),
            ("empty token", vec!["Bearer ".to_owned()]),
            (
                "two headers",
                vec![format!("Bearer {valid}"), format!("Bearer {valid}")],
            ),
        ] {
            let values: Vec<&str> = values.iter().map(String::as_str).collect();
            assert_eq!(
                PublicTokenHash::of_bearer(&headers(&values)),
                None,
                "{case}"
            );
        }
    }
}
