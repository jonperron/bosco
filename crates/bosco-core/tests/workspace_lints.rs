//! Every crate under `crates/` and `modules/` must forbid `unsafe` code, by inheriting the
//! workspace lints or by its own `[lints.rust] unsafe_code = "forbid"`. The capability types of
//! bosco-core and bosco-db (`CoreGrant`) can be forged with `unsafe { std::mem::transmute(()) }`,
//! so this is what keeps a crate that does not depend on them from building one anyway.

use std::fs;
use std::path::{Path, PathBuf};

/// True if the manifest inherits the workspace lints or forbids `unsafe_code` itself.
fn forbids_unsafe(manifest: &str) -> bool {
    let mut section = String::new();
    for line in manifest.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            section = line.trim_matches(['[', ']']).trim().to_owned();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let inherits = section == "lints" && key == "workspace" && value == "true";
        let forbids = matches!(section.as_str(), "lints.rust" | "workspace.lints.rust")
            && key == "unsafe_code"
            && value == "\"forbid\"";
        if inherits || forbids {
            return true;
        }
    }
    false
}

fn manifests(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target"
                && name != "node_modules"
                && !name.to_string_lossy().starts_with('.')
            {
                manifests(&path, found);
            }
        } else if name == "Cargo.toml" {
            found.push(path);
        }
    }
}

#[test]
fn the_rule_accepts_inherited_or_own_forbid_and_refuses_the_rest() {
    assert!(
        forbids_unsafe("[package]\nname = \"m\"\n\n[lints]\nworkspace = true\n"),
        "inherited"
    );
    assert!(
        forbids_unsafe("[lints.rust]\nunsafe_code = \"forbid\"\n"),
        "own forbid"
    );
    assert!(
        !forbids_unsafe("[package]\nname = \"m\"\n"),
        "no lints table"
    );
    assert!(
        !forbids_unsafe("[lints]\nworkspace = false\n"),
        "workspace = false"
    );
    assert!(
        !forbids_unsafe("[lints.rust]\nunsafe_code = \"deny\"\n"),
        "deny can be overridden"
    );
    assert!(
        !forbids_unsafe("[dependencies]\nworkspace = true\n"),
        "key in the wrong table"
    );
    assert!(
        !forbids_unsafe("# [lints]\n# workspace = true\n"),
        "commented out"
    );
}

#[test]
fn the_workspace_forbids_unsafe_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("root Cargo.toml");
    assert!(
        manifest.contains("[workspace.lints.rust]") && forbids_unsafe(&manifest),
        "the root Cargo.toml must set [workspace.lints.rust] unsafe_code = \"forbid\""
    );
}

#[test]
fn every_crate_and_module_forbids_unsafe_code() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    manifests(&root.join("crates"), &mut found);
    manifests(&root.join("modules"), &mut found);
    assert!(
        found.len() >= 5,
        "expected the workspace crates, found {found:?}"
    );
    let offenders: Vec<_> = found
        .iter()
        .filter(|path| !forbids_unsafe(&fs::read_to_string(path).expect("readable manifest")))
        .collect();
    assert!(
        offenders.is_empty(),
        "these crates neither inherit the workspace lints ([lints] workspace = true) nor forbid \
         unsafe_code themselves: {offenders:?}"
    );
}
