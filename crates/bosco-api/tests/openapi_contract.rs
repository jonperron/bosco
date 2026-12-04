//! Compares the Rust OpenAPI document with the committed Nest contract (`apps/api/openapi.json`)
//! over every path the Rust API serves, the schemas they reference, the security schemes and the
//! `info` and `openapi` fields. serde_json sorts object keys, like the Nest generator.
//!
//! See the comparison: `cargo test -p bosco-api --test openapi_contract -- --nocapture`.

#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

const TS_CONTRACT: &str = include_str!("../../../apps/api/openapi.json");

/// Differences the migration accepts, each explained.
const ACCEPTED: [&str; 1] = [
    // The plan builds the Rust contract with utoipa on OpenAPI 3.1; Nest's swagger emits 3.0.
    // The committed contract moves to 3.1 when it is generated from Rust (end of lot R4).
    "~ /openapi: \"3.0.0\" -> \"3.1.0\"",
];

/// Every `#/components/schemas/<name>` reachable from `value`, references followed.
fn referenced_schemas(value: &Value, schemas: &Map<String, Value>, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                let reference = child
                    .as_str()
                    .and_then(|target| target.strip_prefix("#/components/schemas/"));
                match reference {
                    Some(name) if key == "$ref" => {
                        if found.insert(name.to_owned())
                            && let Some(schema) = schemas.get(name)
                        {
                            referenced_schemas(schema, schemas, found);
                        }
                    }
                    _ => referenced_schemas(child, schemas, found),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                referenced_schemas(item, schemas, found);
            }
        }
        _ => {}
    }
}

/// The parts of `document` the comparison covers, for the given paths.
fn project(document: &Value, paths: &BTreeSet<String>) -> Value {
    let all_paths = document["paths"].as_object().cloned().unwrap_or_default();
    let kept: Map<String, Value> = all_paths
        .into_iter()
        .filter(|(path, _)| paths.contains(path))
        .collect();
    let schemas = document["components"]["schemas"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut names = BTreeSet::new();
    referenced_schemas(&Value::Object(kept.clone()), &schemas, &mut names);
    let kept_schemas: Map<String, Value> = names
        .iter()
        .map(|name| {
            (
                name.clone(),
                schemas.get(name).cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    json!({
        "openapi": document["openapi"],
        "info": document["info"],
        "paths": kept,
        "components": {
            "schemas": kept_schemas,
            "securitySchemes": document["components"]["securitySchemes"],
        },
    })
}

/// One line per JSON pointer where `ts` and `rust` differ: `-` only in TS, `+` only in Rust,
/// `~` changed.
fn diff(pointer: &str, ts: &Value, rust: &Value, lines: &mut Vec<String>) {
    match (ts, rust) {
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
        _ if ts != rust => lines.push(format!("~ {pointer}: {ts} -> {rust}")),
        _ => {}
    }
}

#[test]
fn the_rust_contract_matches_nest_on_every_ported_path() {
    let ts: Value = serde_json::from_str(TS_CONTRACT).unwrap();
    let rust = bosco_api::openapi::document().unwrap();
    let rust_paths: BTreeSet<String> = rust["paths"].as_object().unwrap().keys().cloned().collect();
    let ts_paths: BTreeSet<String> = ts["paths"].as_object().unwrap().keys().cloned().collect();

    // A ported path can hold operations still served by Nest only (DELETE /api/people/{id}):
    // they are listed as not yet ported, not compared.
    let mut ts_served = ts.clone();
    let mut unported_operations = Vec::new();
    for path in &rust_paths {
        let rust_item = &rust["paths"][path];
        if let Some(item) = ts_served["paths"][path].as_object_mut() {
            item.retain(|method, _| {
                let served = rust_item.get(method).is_some();
                if !served {
                    unported_operations.push(format!("{} {path}", method.to_uppercase()));
                }
                served
            });
        }
    }
    let mut lines = Vec::new();
    diff(
        "",
        &project(&ts_served, &rust_paths),
        &project(&rust, &rust_paths),
        &mut lines,
    );
    let unported: Vec<&String> = ts_paths.difference(&rust_paths).collect();
    println!("Operations of ported paths not yet ported: {unported_operations:?}");
    println!("Ported paths ({}): {rust_paths:?}", rust_paths.len());
    println!("Diff TS -> Rust ({} lines):", lines.len());
    for line in &lines {
        println!("  {line}");
    }
    println!("Not yet ported ({}):", unported.len());
    for path in &unported {
        println!("  {path}");
    }

    let rust_only: Vec<&String> = rust_paths.difference(&ts_paths).collect();
    assert!(
        rust_only.is_empty(),
        "paths the Nest contract does not have: {rust_only:?}"
    );
    assert_eq!(
        lines, ACCEPTED,
        "the Rust contract drifted from apps/api/openapi.json"
    );
}

/// The career module's ported paths (lot R5 steps 4a and 4b), mounted as `bosco-api` will mount it once
/// registered (step 4c): same comparison, over those paths only.
#[test]
fn the_career_contract_matches_nest_on_its_ported_paths() {
    use utoipa::OpenApi;
    let ts: Value = serde_json::from_str(TS_CONTRACT).unwrap();
    let career = (
        "/api/modules/career",
        bosco_module_career::CareerApi::openapi(),
    );
    let rust = bosco_api::openapi::document_with(vec![career]).unwrap();
    let paths: BTreeSet<String> = rust["paths"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|path| path.starts_with("/api/modules/career/"))
        .cloned()
        .collect();
    let mut lines = Vec::new();
    diff(
        "",
        &project(&ts, &paths),
        &project(&rust, &paths),
        &mut lines,
    );
    println!("Career paths ({}): {paths:?}", paths.len());
    println!("Diff TS -> Rust ({} lines):", lines.len());
    for line in &lines {
        println!("  {line}");
    }
    assert_eq!(
        paths.len(),
        32,
        "the 4a paths (1:1s, profile, objectives), the 4b career paths, growth, training and plan builder"
    );
    assert_eq!(
        lines, ACCEPTED,
        "the career contract drifted from apps/api/openapi.json"
    );
}
