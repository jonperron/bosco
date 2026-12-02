// TypeScript opens what the Rust crate bosco-crypto writes. The Rust side checks its file against
// its generator (crates/bosco-crypto/src/vectors/generate.rs), and passes our vectors too.
import { readFile } from 'node:fs/promises';
import { describe, expect, it } from 'vitest';
import { FORMAT_VERSION } from '../src/format.js';
import type { CryptoVectors } from './vectors/build-vectors.js';
import { checkVectors } from './vectors/check-vectors.js';

const VECTORS_PATH = new URL(
  '../../../crates/bosco-crypto/vectors/crypto-v3-rust.json',
  import.meta.url,
);
const rustVectors = JSON.parse(await readFile(VECTORS_PATH, 'utf8')) as CryptoVectors;

describe('Rust-made crypto test vectors', () => {
  it('are format v3 and not empty', () => {
    expect(rustVectors.formatVersion).toBe(FORMAT_VERSION);
    expect(rustVectors.decrypt.length).toBeGreaterThan(0);
    expect(rustVectors.masterKeyFiles.length).toBeGreaterThan(0);
  });

  checkVectors(rustVectors);
});
