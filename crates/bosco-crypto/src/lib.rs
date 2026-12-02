//! Envelope encryption for Bosco: one data key per manager, wrapped by the installation master
//! key. The Rust port of `@bosco/crypto` (`packages/crypto`), byte for byte: format version 3,
//! XChaCha20-Poly1305 (IETF) with the context as associated data, keyed BLAKE2b-256 fingerprints.
//! Each implementation opens what the other writes (`vectors/`, `packages/crypto/vectors/`).

#![forbid(unsafe_code)]

mod envelope;
mod error;
mod format;
mod keys;
mod master_key_file;
#[cfg(test)]
mod vectors;

pub use envelope::{
    RotatedManagerKey, StoredCiphertext, decrypt, encrypt, generate_manager_key,
    rewrap_manager_key, rotate_manager_key,
};
pub use error::{CryptoError, ErrorKind, Result};
pub use format::{EncryptionContext, FORMAT_VERSION, KEY_BYTES};
pub use keys::{MasterKey, Plaintext};
pub use master_key_file::{MASTER_KEY_FILE_ENV, load_master_key_from_file, parse_master_key_file};
