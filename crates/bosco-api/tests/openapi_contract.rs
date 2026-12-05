//! The committed contract (`apps/api/openapi.json`) is the Rust document, written by
//! `cargo run -p bosco-api --bin openapi`: any drift fails here as well as in
//! `pnpm openapi:check`. That Nest still serves its paths identically is checked on the Nest side
//! (`apps/api/test/openapi-nest-subset.test.ts`).

#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeSet;

use serde_json::Value;

const CONTRACT: &str = include_str!("../../../apps/api/openapi.json");

/// One line per JSON pointer where `committed` and `rust` differ: `-` only committed, `+` only
/// in Rust, `~` changed.
fn diff(pointer: &str, committed: &Value, rust: &Value, lines: &mut Vec<String>) {
    match (committed, rust) {
        (Value::Object(left), Value::Object(right)) => {
            let keys: BTreeSet<&String> = left.keys().chain(right.keys()).collect();
            for key in keys {
                let child = format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1"));
                match (left.get(key), right.get(key)) {
                    (Some(l), Some(r)) => diff(&child, l, r, lines),
                    (Some(l), None) => lines.push(format!("- {child}: {l}")),
                    (None, Some(r)) => lines.push(format!("+ {child}: {r}")),
                    (None, None) => {}
                }
            }
        }
        _ if committed != rust => lines.push(format!("~ {pointer}: {committed} -> {rust}")),
        _ => {}
    }
}

#[test]
fn the_committed_contract_is_the_rust_document() {
    let committed: Value = serde_json::from_str(CONTRACT).unwrap();
    let rust = bosco_api::openapi::document().unwrap();
    let mut lines = Vec::new();
    diff("", &committed, &rust, &mut lines);
    assert!(
        lines.is_empty(),
        "apps/api/openapi.json is stale: run `cargo run -p bosco-api --bin openapi`\n{}",
        lines.join("\n")
    );
}

/// A module joins `REGISTERED_MODULES` and `openapi::document` separately: one missing from the
/// document would be served without reaching the contract or the web client.
#[test]
fn every_registered_module_is_in_the_contract() {
    let rust = bosco_api::openapi::document().unwrap();
    let paths = rust["paths"].as_object().unwrap();
    let missing: Vec<&str> = bosco_api::modules::REGISTERED_MODULES
        .iter()
        .map(|module| module.manifest().name)
        .filter(|name| {
            let mount = format!("/api/modules/{name}/");
            !paths.keys().any(|path| path.starts_with(&mount))
        })
        .collect();
    assert!(
        missing.is_empty(),
        "registered modules with no path in openapi::document: {missing:?}"
    );
}
