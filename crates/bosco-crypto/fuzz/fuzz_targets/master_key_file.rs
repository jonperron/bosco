//! Arbitrary master key file contents: the parser returns a key or an error, never panics, and
//! accepts nothing over the 256-byte limit.
#![no_main]

use std::path::Path;

use bosco_crypto::parse_master_key_file;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(key) = parse_master_key_file(data, Path::new("fuzz")) {
        assert!(data.len() <= 256);
        assert_eq!(key.expose_secret().len(), 32);
    }
});
