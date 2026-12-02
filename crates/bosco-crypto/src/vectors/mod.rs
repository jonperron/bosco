//! Test vectors shared with `@bosco/crypto`, in the schema of
//! `packages/crypto/test/vectors/build-vectors.ts`. TEST-ONLY keys and nonces.
//!
//! - `typescript`: Rust passes every vector TypeScript made (`packages/crypto/vectors`).
//! - `generate`: the vectors Rust makes (`crates/bosco-crypto/vectors`), which the TypeScript
//!   suite opens with the production code (`packages/crypto/test/rust-vectors.test.ts`).

mod check;
mod generate;
mod typescript;

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{CryptoError, ErrorKind};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CryptoVectors {
    pub description: String,
    pub format_version: u8,
    pub master_key_fingerprints: Vec<FingerprintCase>,
    pub master_key_files: Vec<KeyFileCase>,
    pub wrapped_manager_keys: Vec<WrappedKeyCase>,
    pub ciphertexts: Vec<CiphertextCase>,
    pub decrypt: Vec<DecryptCase>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FingerprintCase {
    pub name: String,
    pub master_key: String,
    pub fingerprint: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct KeyFileCase {
    pub name: String,
    pub content: String,
    pub expect: Outcome,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WrappedKeyCase {
    pub name: String,
    pub master_key: String,
    pub owner_id: String,
    pub manager_key: String,
    pub nonce: String,
    pub associated_data: String,
    pub wrapped_key: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CiphertextCase {
    pub name: String,
    pub manager_key: String,
    pub owner_id: String,
    pub purpose: String,
    pub nonce: String,
    pub associated_data: String,
    pub plaintext: String,
    pub ciphertext: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DecryptCase {
    pub name: String,
    pub master_key: String,
    pub wrapped_key: String,
    pub owner_id: String,
    pub purpose: String,
    pub ciphertext: String,
    pub expect: Outcome,
}

/// `{ ok: true, plaintext }`, `{ ok: true, masterKey }` or `{ ok: false, error, message }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Outcome {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plaintext: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Outcome {
    pub fn plaintext(bytes: &[u8]) -> Self {
        Self {
            ok: true,
            plaintext: Some(hex(bytes)),
            master_key: None,
            error: None,
            message: None,
        }
    }

    pub fn master_key(bytes: &[u8]) -> Self {
        Self {
            master_key: Some(hex(bytes)),
            plaintext: None,
            ..Self::plaintext(&[])
        }
    }

    pub fn failure(error: &CryptoError) -> Self {
        Self {
            ok: false,
            plaintext: None,
            master_key: None,
            error: Some(error_name(error.kind()).to_owned()),
            message: Some(error.message().to_owned()),
        }
    }
}

/// The TypeScript class name of each error kind.
pub(crate) fn error_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Crypto => "CryptoError",
        ErrorKind::CiphertextNotOpened => "CiphertextNotOpenedError",
        ErrorKind::UnsupportedFormat => "UnsupportedFormatError",
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn from_hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "odd hex length: {text}");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex"))
        .collect()
}

pub(crate) fn repo_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

pub(crate) fn read_vectors(relative: &str) -> CryptoVectors {
    let path = repo_path(relative);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    serde_json::from_str(&text).expect("vectors parse")
}
