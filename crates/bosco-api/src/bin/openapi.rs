//! Writes the committed OpenAPI contract, `apps/api/openapi.json` (or the path given), from the
//! Rust document: every registered module, keys sorted, two-space indent. `pnpm openapi:check`
//! runs it and fails on drift. Usage: `cargo run -p bosco-api --bin openapi [path]`.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let target = std::env::args_os().nth(1).map_or_else(
        || {
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../apps/api/openapi.json"
            ))
        },
        PathBuf::from,
    );
    let written = bosco_api::openapi::document()
        .and_then(|document| serde_json::to_string_pretty(&document))
        .map_err(std::io::Error::from)
        .and_then(|serialised| {
            // Written aside then renamed: an interrupted run never leaves a truncated contract.
            let partial = target.with_extension("json.partial");
            std::fs::write(&partial, serialised + "\n")?;
            std::fs::rename(&partial, &target)
        });
    match written {
        Ok(()) => {
            println!("{} written", target.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("could not write {}: {error}", target.display());
            ExitCode::FAILURE
        }
    }
}
