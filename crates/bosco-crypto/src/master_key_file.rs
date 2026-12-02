//! Port of `packages/crypto/src/master-key-file.ts`.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use base64ct::{Base64, Encoding};
use zeroize::Zeroizing;

use crate::error::{CryptoError, Result};
use crate::keys::MasterKey;

pub const MASTER_KEY_FILE_ENV: &str = "BOSCO_MASTER_KEY_FILE";
// A 32-byte key is 44 base64 characters; the rest leaves room for whitespace.
const MAX_KEY_FILE_BYTES: usize = 256;

/// What JavaScript's `String.prototype.trim` removes (WhiteSpace and LineTerminator of
/// ECMA-262). Not `char::is_whitespace`: that one keeps U+FEFF and strips U+0085.
fn is_js_whitespace(character: char) -> bool {
    match character {
        // tab, line feed, vertical tab, form feed, carriage return
        '\t'..='\r' => true,
        ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' => true,
        '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}' => true,
        _ => false,
    }
}

fn read_bounded(path: &Path) -> std::io::Result<Zeroizing<Vec<u8>>> {
    // One byte over the limit tells a too-large file apart. The capacity is set up front so the
    // read never reallocates and leaves key bytes behind.
    let mut content = Zeroizing::new(Vec::with_capacity(MAX_KEY_FILE_BYTES + 2));
    File::open(path)?
        .take(MAX_KEY_FILE_BYTES as u64 + 1)
        .read_to_end(&mut content)?;
    Ok(content)
}

/// Reads the installation master key from the file at `path`, the value of
/// `BOSCO_MASTER_KEY_FILE` (pass `std::env::var_os(MASTER_KEY_FILE_ENV).as_deref()`). The file
/// holds the 32-byte key in standard base64, for example the output of `openssl rand -base64 32`.
/// Errors never include the key.
pub fn load_master_key_from_file(path: Option<&OsStr>) -> Result<MasterKey> {
    let path = match path {
        Some(path) if !path.is_empty() => Path::new(path),
        _ => {
            return Err(CryptoError::crypto(format!(
                "{MASTER_KEY_FILE_ENV} is not set: point it at the file holding the base64 master key"
            )));
        }
    };
    let content = read_bounded(path).map_err(|_| {
        CryptoError::crypto(format!(
            "cannot read the master key file at {}",
            path.display()
        ))
    })?;
    parse_master_key_file(&content, path)
}

/// Decodes the content of a master key file; `path` only names the file in error messages.
pub fn parse_master_key_file(content: &[u8], path: &Path) -> Result<MasterKey> {
    let not_base64 = || {
        CryptoError::crypto(format!(
            "the master key file at {} is not valid base64",
            path.display()
        ))
    };
    if content.len() > MAX_KEY_FILE_BYTES {
        return Err(CryptoError::crypto(format!(
            "the master key file at {} is larger than {MAX_KEY_FILE_BYTES} bytes",
            path.display()
        )));
    }
    // TypeScript decodes invalid UTF-8 to U+FFFD, which no trim removes and no base64 accepts:
    // either way the file is not valid base64.
    let text = std::str::from_utf8(content).map_err(|_| not_base64())?;
    // Strict standard alphabet with padding and canonical trailing bits, like libsodium's
    // sodium_base642bin(ORIGINAL); constant time over the key.
    let mut decoded = Zeroizing::new([0_u8; MAX_KEY_FILE_BYTES]);
    let key = Base64::decode(text.trim_matches(is_js_whitespace), decoded.as_mut_slice())
        .map_err(|_| not_base64())?;
    MasterKey::from_bytes(key)
}
