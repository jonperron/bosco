//! Rust opens what TypeScript writes: every vector of `packages/crypto/vectors/crypto-v3.json`.

use super::check::check_vectors;
use super::read_vectors;

#[test]
fn passes_every_typescript_vector() {
    let vectors = read_vectors("packages/crypto/vectors/crypto-v3.json");
    assert!(!vectors.decrypt.is_empty() && !vectors.master_key_files.is_empty());
    check_vectors(&vectors, "ts-vectors");
}
