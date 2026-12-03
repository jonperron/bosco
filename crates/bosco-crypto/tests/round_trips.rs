//! Property tests over the public API: round trips, and parsers that return errors, never panic.
// The whole file is test code (clippy.toml allows unwrap only inside #[test] functions).
#![allow(clippy::unwrap_used)]

use std::path::Path;

use base64ct::{Base64, Encoding};
use bosco_crypto::{
    EncryptionContext, ErrorKind, FORMAT_VERSION, MasterKey, StoredCiphertext, decrypt, encrypt,
    generate_manager_key, parse_master_key_file, rewrap_manager_key, rotate_manager_key,
};
use proptest::prelude::*;

fn master_key(bytes: [u8; 32]) -> MasterKey {
    MasterKey::from_bytes(&bytes).unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn encrypt_then_decrypt_returns_the_plaintext(
        key in any::<[u8; 32]>(),
        plaintext in proptest::collection::vec(any::<u8>(), 0..2048),
        owner_id in "\\PC{1,40}",
        purpose in "\\PC{1,80}",
    ) {
        let master = master_key(key);
        let wrapped = generate_manager_key(&master, &owner_id).unwrap();
        let context = EncryptionContext { owner_id: &owner_id, purpose: &purpose };
        let ciphertext = encrypt(&plaintext, &wrapped, &master, &context).unwrap();
        prop_assert_eq!(ciphertext.first(), Some(&FORMAT_VERSION));
        prop_assert_eq!(ciphertext.len(), 1 + 24 + plaintext.len() + 16);
        let opened = decrypt(&ciphertext, &wrapped, &master, &context).unwrap();
        prop_assert_eq!(opened.expose_secret(), plaintext.as_slice());

        let other = EncryptionContext { owner_id: &owner_id, purpose: &format!("{purpose}x") };
        let error = decrypt(&ciphertext, &wrapped, &master, &other).err().unwrap();
        prop_assert_eq!(error.kind(), ErrorKind::CiphertextNotOpened);
    }

    #[test]
    fn rewrap_and_rotate_keep_the_data_readable(
        old_key in any::<[u8; 32]>(),
        new_key in any::<[u8; 32]>(),
        plaintexts in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..64), 0..4),
    ) {
        prop_assume!(old_key != new_key);
        let (old, new) = (master_key(old_key), master_key(new_key));
        let owner_id = "00000000-0000-4000-8000-00000000000a";
        let wrapped = generate_manager_key(&old, owner_id).unwrap();
        let purposes: Vec<String> = (0..plaintexts.len()).map(|index| format!("note:{index}")).collect();
        let ciphertexts: Vec<Vec<u8>> = plaintexts
            .iter()
            .zip(&purposes)
            .map(|(plaintext, purpose)| {
                let context = EncryptionContext { owner_id, purpose };
                encrypt(plaintext, &wrapped, &old, &context).unwrap()
            })
            .collect();

        let rewrapped = rewrap_manager_key(&wrapped, owner_id, &old, &new).unwrap();
        prop_assert_ne!(&rewrapped, &wrapped);
        // Resumable: a key already under the new master key comes back unchanged.
        prop_assert_eq!(&rewrap_manager_key(&rewrapped, owner_id, &old, &new).unwrap(), &rewrapped);

        let items: Vec<StoredCiphertext<'_>> = ciphertexts
            .iter()
            .zip(&purposes)
            .map(|(ciphertext, purpose)| StoredCiphertext { ciphertext, purpose })
            .collect();
        let rotated = rotate_manager_key(&rewrapped, &new, owner_id, &items).unwrap();
        prop_assert_eq!(rotated.ciphertexts.len(), items.len());
        for ((ciphertext, purpose), plaintext) in rotated.ciphertexts.iter().zip(&purposes).zip(&plaintexts) {
            let context = EncryptionContext { owner_id, purpose };
            let opened = decrypt(ciphertext, &rotated.wrapped_key, &new, &context).unwrap();
            prop_assert_eq!(opened.expose_secret(), plaintext.as_slice());
        }
    }

    #[test]
    fn master_key_file_round_trips(
        key in any::<[u8; 32]>(),
        before in "[ \t\r\n\u{a0}\u{feff}\u{3000}]{0,8}",
        after in "[ \t\r\n\u{a0}\u{2028}\u{3000}]{0,8}",
    ) {
        let content = format!("{before}{}{after}", Base64::encode_string(&key));
        let parsed = parse_master_key_file(content.as_bytes(), Path::new("key")).unwrap();
        prop_assert_eq!(parsed.expose_secret(), &key);
    }

    #[test]
    fn arbitrary_bytes_never_panic(
        data in proptest::collection::vec(any::<u8>(), 0..512),
        key in any::<[u8; 32]>(),
    ) {
        let master = master_key(key);
        let context = EncryptionContext { owner_id: "owner", purpose: "purpose" };
        let wrapped = generate_manager_key(&master, "owner").unwrap();
        prop_assert!(decrypt(&data, &wrapped, &master, &context).is_err());
        prop_assert!(decrypt(&wrapped, &data, &master, &context).is_err());
        let rewrap = rewrap_manager_key(&data, "owner", &master, &master_key([0; 32]));
        prop_assert!(rewrap.is_err() || key == [0; 32]);
        // Any outcome is fine; it must just return.
        let _parsed = parse_master_key_file(&data, Path::new("key")).is_ok();
    }
}

#[test]
fn version_is_checked_before_anything_else() {
    let master = master_key([7; 32]);
    let wrapped = generate_manager_key(&master, "owner").unwrap();
    let context = EncryptionContext {
        owner_id: "owner",
        purpose: "purpose",
    };
    for version in [0_u8, 1, 2, 4, 255] {
        let error = decrypt(&[version], &wrapped, &master, &context)
            .err()
            .unwrap();
        assert_eq!(
            error.kind(),
            ErrorKind::UnsupportedFormat,
            "version {version}"
        );
    }
}
