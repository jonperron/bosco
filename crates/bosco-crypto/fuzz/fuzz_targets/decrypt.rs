//! Arbitrary ciphertexts and wrapped keys: decrypt and rewrap must return, never panic.
#![no_main]

use std::sync::OnceLock;

use bosco_crypto::{
    EncryptionContext, MasterKey, decrypt, generate_manager_key, rewrap_manager_key,
};
use libfuzzer_sys::fuzz_target;

const OWNER: &str = "00000000-0000-4000-8000-00000000000a";

fn keys() -> &'static (MasterKey, MasterKey, Vec<u8>) {
    static KEYS: OnceLock<(MasterKey, MasterKey, Vec<u8>)> = OnceLock::new();
    KEYS.get_or_init(|| {
        let master = MasterKey::from_bytes(&[0x42; 32]).unwrap();
        let wrapped = generate_manager_key(&master, OWNER).unwrap();
        (master, MasterKey::from_bytes(&[0x43; 32]).unwrap(), wrapped)
    })
}

fuzz_target!(|data: &[u8]| {
    let (master, other_master, wrapped) = keys();
    let context = EncryptionContext {
        owner_id: OWNER,
        purpose: "one-on-one-note:fuzz",
    };
    // The data as a ciphertext under a valid key, then as the wrapped key itself.
    assert!(decrypt(data, wrapped, master, &context).is_err());
    assert!(decrypt(wrapped, data, master, &context).is_err());
    // The wrapped key itself (say, from a corpus seed) is the one input that rewraps.
    let rewrapped = rewrap_manager_key(data, OWNER, master, other_master);
    assert_eq!(rewrapped.is_ok(), data == wrapped.as_slice());
});
