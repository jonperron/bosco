// Which API the e2e run targets (see playwright.config.ts). No Playwright import: the config
// reads this file too.

/** E2E_BACKEND=rust: the mixed run, every module route on the Rust API. */
export const rustBackend = process.env['E2E_BACKEND'] === 'rust';

/**
 * Modules only the Rust API registers (Nest's registry.ts lacks them): enabled on the Rust server
 * of the mixed run only, since Nest refuses an unknown BOSCO_MODULES name. Their specs call
 * `skipUnlessRustBackend` (fixtures.ts).
 */
export const RUST_ONLY_MODULES: readonly string[] = [];
