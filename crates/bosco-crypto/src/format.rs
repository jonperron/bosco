//! Port of `packages/crypto/src/format.ts`: the byte format both implementations share.

use chacha20poly1305::aead::{Aead, AeadInOut, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::error::{CryptoError, ErrorKind, Result};

/// First byte of every wrapped key and ciphertext.
// 3: the wrapped key holds the data key alone (v2 also bound a recovery public key, now dropped).
pub const FORMAT_VERSION: u8 = 3;
pub const KEY_BYTES: usize = 32;
pub(crate) const NONCE_BYTES: usize = 24;
const TAG_BYTES: usize = 16;

pub(crate) type KeyBytes = [u8; KEY_BYTES];
pub(crate) type NonceBytes = [u8; NONCE_BYTES];

pub(crate) const NOT_OPENED: &str = "decryption failed: wrong key, context or tampered data";

/// Who owns the data key and what the data is.
#[derive(Debug, Clone, Copy)]
pub struct EncryptionContext<'a> {
    /// The manager who owns the data key.
    pub owner_id: &'a str,
    /// What the data is and which record holds it, for example `one-on-one-note:<id>`. Including
    /// the record id stops a ciphertext from being moved to another row of the same owner.
    pub purpose: &'a str,
}

pub(crate) fn require_text(value: &str, label: &str) -> Result<()> {
    if value.is_empty() {
        return Err(CryptoError::crypto(format!("{label} must not be empty")));
    }
    Ok(())
}

/// `JSON.stringify` of a string (ECMA-262 QuoteJSONString). Rust strings are valid UTF-8, so the
/// lone-surrogate escapes of that algorithm never apply.
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if u32::from(control) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

// JSON keeps the fields apart ("a","b,c" != "a,b","c") and the label separates key from data.
pub(crate) fn manager_key_data(owner_id: &str) -> String {
    format!(
        "[\"bosco\",{FORMAT_VERSION},\"manager-key\",{}]",
        json_string(owner_id),
    )
}

pub(crate) fn content_data(context: &EncryptionContext<'_>) -> String {
    format!(
        "[\"bosco\",{FORMAT_VERSION},\"data\",{},{}]",
        json_string(context.owner_id),
        json_string(context.purpose),
    )
}

fn read_versioned(data: &[u8], min_body_length: usize) -> Result<&[u8]> {
    // The version first: a short input of another version is still one this code cannot read.
    let Some((&version, body)) = data.split_first() else {
        return Err(CryptoError::new(
            ErrorKind::UnsupportedFormat,
            "malformed input: no format version",
        ));
    };
    if version != FORMAT_VERSION {
        return Err(CryptoError::new(
            ErrorKind::UnsupportedFormat,
            format!("unsupported format version {version}"),
        ));
    }
    if body.len() < min_body_length {
        return Err(CryptoError::crypto("malformed input: too short"));
    }
    Ok(body)
}

fn cipher(key: &KeyBytes) -> Result<XChaCha20Poly1305> {
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| CryptoError::crypto("invalid key length"))
}

pub(crate) fn random_nonce() -> Result<NonceBytes> {
    let mut nonce = [0_u8; NONCE_BYTES];
    getrandom::fill(&mut nonce)
        .map_err(|_| CryptoError::crypto("the system random generator failed"))?;
    Ok(nonce)
}

/// version || nonce || XChaCha20-Poly1305(message, associated_data), under a fresh random nonce.
pub(crate) fn seal_aead(message: &[u8], associated_data: &str, key: &KeyBytes) -> Result<Vec<u8>> {
    seal_with_nonce(message, associated_data, key, &random_nonce()?)
}

/// Caller-chosen nonce, for the test vector generator only.
#[cfg(test)]
pub(crate) fn seal_aead_with_nonce(
    message: &[u8],
    associated_data: &str,
    key: &KeyBytes,
    nonce: &NonceBytes,
) -> Result<Vec<u8>> {
    seal_with_nonce(message, associated_data, key, nonce)
}

// Private: outside tests, the only caller is seal_aead, so no nonce is ever chosen by a caller.
fn seal_with_nonce(
    message: &[u8],
    associated_data: &str,
    key: &KeyBytes,
    nonce: &NonceBytes,
) -> Result<Vec<u8>> {
    let payload = Payload {
        msg: message,
        aad: associated_data.as_bytes(),
    };
    let body = cipher(key)?
        .encrypt(&XNonce::from(*nonce), payload)
        .map_err(|_| CryptoError::crypto("encryption failed: message too long"))?;
    let mut out = Vec::with_capacity(1 + NONCE_BYTES + body.len());
    out.push(FORMAT_VERSION);
    out.extend_from_slice(nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

pub(crate) fn open_aead(
    sealed: &[u8],
    associated_data: &str,
    key: &KeyBytes,
) -> Result<Zeroizing<Vec<u8>>> {
    let payload = read_versioned(sealed, NONCE_BYTES + TAG_BYTES)?;
    let (nonce, body) = payload
        .split_first_chunk::<NONCE_BYTES>()
        .ok_or_else(|| CryptoError::crypto("malformed input: too short"))?;
    // Decrypted in place inside a zeroized buffer, so no plaintext copy outlives the caller's.
    let mut buffer = Zeroizing::new(Vec::with_capacity(body.len()));
    buffer.extend_from_slice(body);
    cipher(key)?
        .decrypt_in_place(
            &XNonce::from(*nonce),
            associated_data.as_bytes(),
            &mut *buffer,
        )
        .map_err(|_| CryptoError::crypto(NOT_OPENED))?;
    Ok(buffer)
}

/// version || nonce || XChaCha20-Poly1305(manager_key, manager_key_data)
pub(crate) fn wrap_manager_key(
    manager_key: &KeyBytes,
    owner_id: &str,
    master_key: &KeyBytes,
) -> Result<Vec<u8>> {
    seal_aead(manager_key, &manager_key_data(owner_id), master_key)
}

/// Caller-chosen nonce, for the test vector generator only.
#[cfg(test)]
pub(crate) fn wrap_manager_key_with_nonce(
    manager_key: &KeyBytes,
    owner_id: &str,
    master_key: &KeyBytes,
    nonce: &NonceBytes,
) -> Result<Vec<u8>> {
    seal_aead_with_nonce(manager_key, &manager_key_data(owner_id), master_key, nonce)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_matches_json_stringify() {
        // Expected values from node: JSON.stringify(value)
        let cases = [
            ("plain", "\"plain\""),
            ("q\"b\\s/", "\"q\\\"b\\\\s/\""),
            ("\u{8}\u{c}\n\r\t", "\"\\b\\f\\n\\r\\t\""),
            ("\u{0}\u{1f}\u{7f}", "\"\\u0000\\u001f\u{7f}\""),
            ("é\u{2028}😀", "\"é\u{2028}😀\""),
        ];
        for (value, expected) in cases {
            assert_eq!(json_string(value), expected, "{value:?}");
        }
    }

    #[test]
    fn rejects_versions_before_length() {
        let error = open_aead(&[2, 0], "aad", &[0; KEY_BYTES]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnsupportedFormat);
        assert_eq!(error.message(), "unsupported format version 2");
    }
}
