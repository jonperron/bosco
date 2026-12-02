//! Runs one vector file through the Rust implementation.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{CryptoVectors, DecryptCase, Outcome, from_hex, hex};
use crate::format::{
    EncryptionContext, FORMAT_VERSION, NonceBytes, content_data, manager_key_data,
    seal_aead_with_nonce, wrap_manager_key_with_nonce,
};
use crate::{MasterKey, decrypt, load_master_key_from_file};

fn key(text: &str) -> [u8; 32] {
    from_hex(text).try_into().expect("32-byte key")
}

fn nonce(text: &str) -> NonceBytes {
    from_hex(text).try_into().expect("24-byte nonce")
}

pub(crate) fn decrypt_outcome(case: &DecryptCase) -> Outcome {
    let context = EncryptionContext {
        owner_id: &case.owner_id,
        purpose: &case.purpose,
    };
    let result = MasterKey::from_bytes(&from_hex(&case.master_key)).and_then(|master_key| {
        decrypt(
            &from_hex(&case.ciphertext),
            &from_hex(&case.wrapped_key),
            &master_key,
            &context,
        )
    });
    match result {
        Ok(plaintext) => Outcome::plaintext(plaintext.expose_secret()),
        Err(error) => Outcome::failure(&error),
    }
}

/// `{path}` in an expected message stands for the file's path.
pub(crate) fn key_file_outcome(path: &Path, content: &str) -> Outcome {
    std::fs::write(path, content).expect("write key file");
    match load_master_key_from_file(Some(path.as_os_str())) {
        Ok(master_key) => Outcome::master_key(master_key.expose_secret()),
        Err(error) => {
            let mut outcome = Outcome::failure(&error);
            outcome.message = outcome
                .message
                .map(|message| message.replace(&path.display().to_string(), "{path}"));
            outcome
        }
    }
}

/// A fresh directory per call: tests run in parallel and each removes its own.
pub(crate) fn key_file_directory(label: &str) -> std::path::PathBuf {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "bosco-crypto-{label}-{}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).expect("temp dir");
    directory
}

pub(crate) fn check_vectors(vectors: &CryptoVectors, label: &str) {
    assert_eq!(vectors.format_version, FORMAT_VERSION);

    for case in &vectors.master_key_fingerprints {
        let master_key = MasterKey::from_bytes(&from_hex(&case.master_key)).expect("master key");
        let fingerprint = master_key.fingerprint().expect("fingerprint");
        assert_eq!(
            hex(&fingerprint),
            case.fingerprint,
            "fingerprint {}",
            case.name
        );
    }

    let directory = key_file_directory(label);
    for case in &vectors.master_key_files {
        let outcome = key_file_outcome(&directory.join(&case.name), &case.content);
        assert_eq!(outcome, case.expect, "master key file {}", case.name);
    }
    std::fs::remove_dir_all(&directory).expect("remove temp dir");

    for case in &vectors.wrapped_manager_keys {
        assert_eq!(
            manager_key_data(&case.owner_id),
            case.associated_data,
            "{}",
            case.name
        );
        let wrapped = wrap_manager_key_with_nonce(
            &key(&case.manager_key),
            &case.owner_id,
            &key(&case.master_key),
            &nonce(&case.nonce),
        )
        .expect("wrap");
        assert_eq!(hex(&wrapped), case.wrapped_key, "wrapped key {}", case.name);
    }

    for case in &vectors.ciphertexts {
        let context = EncryptionContext {
            owner_id: &case.owner_id,
            purpose: &case.purpose,
        };
        let associated_data = content_data(&context);
        assert_eq!(associated_data, case.associated_data, "{}", case.name);
        let sealed = seal_aead_with_nonce(
            &from_hex(&case.plaintext),
            &associated_data,
            &key(&case.manager_key),
            &nonce(&case.nonce),
        )
        .expect("seal");
        assert_eq!(hex(&sealed), case.ciphertext, "ciphertext {}", case.name);
        let opened = vectors
            .decrypt
            .iter()
            .any(|vector| vector.expect.ok && vector.ciphertext == case.ciphertext);
        assert!(
            opened,
            "no opening decrypt case for ciphertext {}",
            case.name
        );
    }

    for case in &vectors.decrypt {
        assert_eq!(decrypt_outcome(case), case.expect, "decrypt {}", case.name);
    }
}

#[test]
fn missing_key_file_variable_is_reported() {
    for path in [None, Some(OsStr::new(""))] {
        let error = load_master_key_from_file(path).err().expect("error");
        assert_eq!(
            error.message(),
            "BOSCO_MASTER_KEY_FILE is not set: point it at the file holding the base64 master key"
        );
    }
}

#[test]
fn unreadable_key_file_is_reported_without_content() {
    let path = key_file_directory("missing").join("absent");
    let error = load_master_key_from_file(Some(path.as_os_str()))
        .err()
        .expect("error");
    assert_eq!(
        error.message(),
        format!("cannot read the master key file at {}", path.display())
    );
}
