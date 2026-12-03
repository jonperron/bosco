//! Builds the Rust-made vectors (`crates/bosco-crypto/vectors/crypto-v3-rust.json`), which the
//! TypeScript suite opens. TEST-ONLY: every key and nonce below is a public constant. Regenerate
//! with `pnpm --filter @bosco/crypto-rs vectors:generate`; the drift test fails otherwise.

use base64ct::{Base64, Encoding};

use super::check::{check_vectors, decrypt_outcome, key_file_directory, key_file_outcome};
use super::{
    CiphertextCase, CryptoVectors, DecryptCase, FingerprintCase, KeyFileCase, Outcome,
    WrappedKeyCase, hex, read_vectors, repo_path,
};
use crate::MasterKey;
use crate::format::{
    EncryptionContext, FORMAT_VERSION, NonceBytes, content_data, manager_key_data,
    seal_aead_with_nonce, wrap_manager_key_with_nonce,
};

const RUST_VECTORS: &str = "crates/bosco-crypto/vectors/crypto-v3-rust.json";

fn pattern<const N: usize>(first: u8) -> [u8; N] {
    std::array::from_fn(|index| first.wrapping_add(index as u8))
}

// TEST-ONLY constants, distinct from the TypeScript ones so the other side sees new bytes.
const OWNER_C: &str = "00000000-0000-4000-8000-00000000000c";
/// Exercises the JSON escaping of the associated data on both sides.
const OWNER_ESCAPED: &str = "owner \"quoted\" \\ back\u{1}\n\té😀";
const PURPOSE_C: &str = "one-on-one-note:00000000-0000-4000-8000-000000000201";
const PURPOSE_ESCAPED: &str = "note:\"x\"\\\u{0}\u{1f}\u{7f}\u{2028}\u{2029}</script>日本";
const OTHER_PURPOSE: &str = "one-on-one-note:00000000-0000-4000-8000-000000000202";

fn wrapped(
    name: &str,
    manager_key: [u8; 32],
    owner_id: &str,
    master_key: [u8; 32],
    nonce: NonceBytes,
) -> WrappedKeyCase {
    let wrapped_key = wrap_manager_key_with_nonce(&manager_key, owner_id, &master_key, &nonce);
    WrappedKeyCase {
        name: name.to_owned(),
        master_key: hex(&master_key),
        owner_id: owner_id.to_owned(),
        manager_key: hex(&manager_key),
        nonce: hex(&nonce),
        associated_data: manager_key_data(owner_id),
        wrapped_key: hex(&wrapped_key.expect("wrap")),
    }
}

fn sealed(
    name: &str,
    manager_key: [u8; 32],
    context: EncryptionContext<'_>,
    plaintext: &[u8],
    nonce: NonceBytes,
) -> CiphertextCase {
    let associated_data = content_data(&context);
    let ciphertext = seal_aead_with_nonce(plaintext, &associated_data, &manager_key, &nonce);
    CiphertextCase {
        name: name.to_owned(),
        manager_key: hex(&manager_key),
        owner_id: context.owner_id.to_owned(),
        purpose: context.purpose.to_owned(),
        nonce: hex(&nonce),
        associated_data,
        plaintext: hex(plaintext),
        ciphertext: hex(&ciphertext.expect("seal")),
    }
}

fn key_files(master_key: &[u8; 32]) -> Vec<KeyFileCase> {
    let encoded = Base64::encode_string(master_key);
    let (head, tail) = encoded.split_at(20);
    // The last data character carries 4 key bits and 2 padding bits; 'B' after 'A'... sets one.
    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let last = encoded.as_bytes()[42] as char;
    let bumped = alphabet.as_bytes()[alphabet.find(last).expect("alphabet") + 1] as char;
    let non_canonical = format!("{}{bumped}=", &encoded[..42]);
    let at_limit = format!("{encoded}{}  ", "\u{3000}".repeat(70));
    let contents = [
        ("canonical", format!("{encoded}\n")),
        ("no-padding", encoded.trim_end_matches('=').to_owned()),
        ("non-canonical-trailing-bits", non_canonical),
        ("double-padding", format!("{encoded}=")),
        ("interior-newline", format!("{head}\n{tail}")),
        ("byte-order-mark", format!("\u{feff}{encoded}")),
        (
            "no-break-and-ideographic-space",
            format!("\u{a0}{encoded}\u{3000}"),
        ),
        ("next-line-not-trimmed", format!("{encoded}\u{85}")),
        ("line-separator", format!("{encoded}\u{2028}")),
        ("48-byte-key", Base64::encode_string(&pattern::<48>(0x01))),
        ("multibyte-whitespace-256-bytes", at_limit.clone()),
        ("multibyte-whitespace-257-bytes", format!("{at_limit} ")),
    ];
    let directory = key_file_directory("generate");
    let cases = contents
        .into_iter()
        .map(|(name, content)| KeyFileCase {
            name: name.to_owned(),
            expect: key_file_outcome(&directory.join(name), &content),
            content,
        })
        .collect();
    std::fs::remove_dir_all(&directory).expect("remove temp dir");
    cases
}

fn with_byte(hex_text: &str, index: usize, value: u8) -> String {
    let mut bytes = super::from_hex(hex_text);
    bytes[index] = value;
    hex(&bytes)
}

pub(crate) fn build_vectors() -> CryptoVectors {
    let master_c = pattern::<32>(0x90);
    let master_d = pattern::<32>(0xb0);
    let manager_c = pattern::<32>(0xd0);
    let manager_d = pattern::<32>(0xf0);
    let context_c = EncryptionContext {
        owner_id: OWNER_C,
        purpose: PURPOSE_C,
    };
    let context_escaped = EncryptionContext {
        owner_id: OWNER_ESCAPED,
        purpose: PURPOSE_ESCAPED,
    };

    let wrapped_manager_keys = vec![
        wrapped(
            "owner-c-under-master-c",
            manager_c,
            OWNER_C,
            master_c,
            pattern(0x11),
        ),
        wrapped(
            "escaped-owner-under-master-c",
            manager_d,
            OWNER_ESCAPED,
            master_c,
            pattern(0x12),
        ),
        wrapped(
            "owner-c-under-master-d",
            manager_c,
            OWNER_C,
            master_d,
            pattern(0x13),
        ),
    ];
    let long: Vec<u8> = (0..1000_u32).map(|index| (index * 7 % 256) as u8).collect();
    let note = "Rust-made note: point d'étape, équipe plateforme.".as_bytes();
    let ciphertexts = vec![
        sealed("long-plaintext", manager_c, context_c, &long, pattern(0x21)),
        sealed("empty-plaintext", manager_c, context_c, &[], pattern(0x22)),
        sealed(
            "escaped-context",
            manager_d,
            context_escaped,
            note,
            pattern(0x23),
        ),
    ];
    // Sealed exactly like a wrapped key: it opens, then fails the 32-byte payload check.
    let short_payload = seal_aead_with_nonce(
        &pattern::<33>(0x80),
        &manager_key_data(OWNER_C),
        &master_c,
        &pattern(0x14),
    )
    .expect("seal");

    let wrapped_c = &wrapped_manager_keys[0].wrapped_key;
    let long_ciphertext = &ciphertexts[0].ciphertext;
    let base = |name: &str| DecryptCase {
        name: name.to_owned(),
        master_key: hex(&master_c),
        wrapped_key: wrapped_c.clone(),
        owner_id: OWNER_C.to_owned(),
        purpose: PURPOSE_C.to_owned(),
        ciphertext: long_ciphertext.clone(),
        expect: Outcome::plaintext(&[]),
    };
    let mut decrypt = vec![
        base("opens-long-plaintext"),
        DecryptCase {
            ciphertext: ciphertexts[1].ciphertext.clone(),
            ..base("opens-empty-plaintext")
        },
        DecryptCase {
            wrapped_key: wrapped_manager_keys[1].wrapped_key.clone(),
            owner_id: OWNER_ESCAPED.to_owned(),
            purpose: PURPOSE_ESCAPED.to_owned(),
            ciphertext: ciphertexts[2].ciphertext.clone(),
            ..base("opens-escaped-context")
        },
        DecryptCase {
            master_key: hex(&master_d),
            wrapped_key: wrapped_manager_keys[2].wrapped_key.clone(),
            ..base("opens-with-key-under-master-d")
        },
        DecryptCase {
            purpose: OTHER_PURPOSE.to_owned(),
            ..base("wrong-purpose")
        },
        DecryptCase {
            wrapped_key: wrapped_manager_keys[1].wrapped_key.clone(),
            ..base("wrapped-key-of-escaped-owner")
        },
        DecryptCase {
            ciphertext: with_byte(long_ciphertext, long_ciphertext.len() / 2 - 1, 0),
            ..base("tampered-tag")
        },
        DecryptCase {
            ciphertext: long_ciphertext[..80].to_owned(),
            ..base("truncated-to-40-bytes")
        },
        DecryptCase {
            ciphertext: long_ciphertext[..82].to_owned(),
            ..base("truncated-to-41-bytes")
        },
        DecryptCase {
            ciphertext: "03".to_owned(),
            ..base("version-byte-only")
        },
        DecryptCase {
            ciphertext: with_byte(long_ciphertext, 0, 0),
            ..base("ciphertext-version-0")
        },
        DecryptCase {
            ciphertext: with_byte(long_ciphertext, 0, 0xff),
            ..base("ciphertext-version-255")
        },
        DecryptCase {
            wrapped_key: with_byte(wrapped_c, 0, 1),
            ..base("wrapped-key-version-1")
        },
        DecryptCase {
            wrapped_key: hex(&short_payload),
            ..base("wrapped-key-33-byte-payload")
        },
        DecryptCase {
            master_key: hex(&pattern::<33>(0x90)),
            ..base("master-key-33-bytes")
        },
    ];
    for case in &mut decrypt {
        case.expect = decrypt_outcome(case);
    }

    CryptoVectors {
        description: format!(
            "Crypto test vectors made by the Rust crate bosco-crypto, format v{FORMAT_VERSION}. \
             TEST-ONLY keys and nonces: public constants, never use them outside tests. Bytes \
             are lowercase hex. Generated by crates/bosco-crypto/src/vectors/generate.rs; \
             opened by packages/crypto/test/rust-vectors.test.ts."
        ),
        format_version: FORMAT_VERSION,
        master_key_fingerprints: [("master-key-c", master_c), ("master-key-d", master_d)]
            .into_iter()
            .map(|(name, key)| FingerprintCase {
                name: name.to_owned(),
                master_key: hex(&key),
                fingerprint: hex(&MasterKey::from_bytes(&key)
                    .and_then(|k| k.fingerprint())
                    .expect("fp")),
            })
            .collect(),
        master_key_files: key_files(&master_c),
        wrapped_manager_keys,
        ciphertexts,
        decrypt,
    }
}

#[test]
fn committed_rust_vectors_match_the_generator() {
    let built = build_vectors();
    if std::env::var_os("UPDATE_CRYPTO_VECTORS").is_some() {
        // A stray variable in CI would turn the drift check into a rewrite that always passes.
        assert!(
            std::env::var_os("CI").is_none(),
            "UPDATE_CRYPTO_VECTORS must not be set in CI"
        );
        let text = serde_json::to_string_pretty(&built).expect("serialize");
        // Write then rename, so an interrupted run never leaves half a file behind.
        let target = repo_path(RUST_VECTORS);
        let partial = target.with_extension("json.partial");
        std::fs::write(&partial, format!("{text}\n")).expect("write vectors");
        std::fs::rename(&partial, &target).expect("replace vectors");
    }
    assert_eq!(
        read_vectors(RUST_VECTORS),
        built,
        "regenerate: pnpm --filter @bosco/crypto-rs vectors:generate"
    );
}

#[test]
fn rust_vectors_pass_the_rust_checks() {
    check_vectors(&build_vectors(), "rust-vectors");
}
