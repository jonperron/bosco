//! The R0 GDPR baseline (`baseline/gdpr-export-demo.json`, written by Nest) against the Rust
//! export document: seed person 4, exported by the seeded manager through `GdprService`, with
//! the baseline's module sections passed through the module seam, must serialise the same.
// Helpers outside #[test] fns abort the test on a failed step too.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::path::PathBuf;
use std::process::Command;

use bosco_contract::{GdprService, GdprSubject, PersonId, RightsService};
use bosco_db::accounts::{self, OidcIdentity};
use bosco_db::sessions;
use common::with_migrated_database;
use serde_json::{Value, json};
use uuid::{Uuid, uuid};

/// The seeded manager (the local account's person in the Nest run) and seed person 4.
const MANAGER: Uuid = uuid!("00000000-0000-4000-8000-000100000000");
const EXPORTED: Uuid = uuid!("00000000-0000-4000-8000-000100000004");
const RUN: &str = "<timestamp of the run>";

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn seed_with_nest(url: &str) {
    let output = Command::new("pnpm")
        .args(["--filter", "@bosco/db", "db:seed"])
        .current_dir(workspace_root())
        .env("DATABASE_URL", url)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "pnpm db:seed failed:\n{stderr}");
}

/// Like Nest's `normaliseExport`: a time written by the run, not the seed, is a placeholder.
/// `2026-01-01T00:00:00.000Z`: 24 characters, a `T` at 10, a `Z` at the end.
fn is_run_time(text: &str) -> bool {
    text.len() == 24
        && text.as_bytes().get(10) == Some(&b'T')
        && text.ends_with('Z')
        && text >= "2026-01-01"
}

fn normalise(value: &mut Value) {
    match value {
        Value::String(text) if is_run_time(text) => *text = RUN.to_owned(),
        Value::Array(items) => items.iter_mut().for_each(normalise),
        Value::Object(fields) => fields.values_mut().for_each(normalise),
        _ => {}
    }
}

/// The same, on pretty-printed text: a `Value` sorts its keys, the text keeps their order.
fn normalise_text(text: &str) -> String {
    let lines = text.lines().map(|line| {
        let Some((key, rest)) = line.split_once(": \"") else {
            return line.to_owned();
        };
        match rest.split_once('"') {
            Some((value, tail)) if is_run_time(value) => format!("{key}: \"{RUN}\"{tail}"),
            _ => line.to_owned(),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The text before the `modules` section (a `serde_json::Map` sorts its keys; Nest's order is
/// the enabled modules').
fn core_part(text: &str) -> &str {
    text.split_once("\n  \"modules\": ").unwrap().0
}

#[tokio::test]
async fn the_export_of_the_seed_matches_the_r0_baseline() {
    with_migrated_database(|pool, url| async move {
        seed_with_nest(&url);
        let (display_name, email): (String, String) =
            sqlx::query_as("select display_name, email from core.person where id = $1")
                .bind(MANAGER)
                .fetch_one(&pool)
                .await
                .unwrap();
        // The manager signs in: their account links to their person by email.
        let identity = OidcIdentity {
            subject: "sub-manager".to_owned(),
            email,
            display_name,
        };
        let account = accounts::upsert_account_from_oidc(&pool, &identity)
            .await
            .unwrap();
        assert_eq!(
            account.person_id,
            Some(MANAGER),
            "linked to the seeded manager"
        );
        let session = sessions::create_session(&pool, account.id, 3600)
            .await
            .unwrap();
        let rights = RightsService::new(pool.clone(), false);
        let manager = rights.manager_for_session(&session.token).await.unwrap();
        let subject = GdprSubject::resolve(&rights, &manager, PersonId(EXPORTED))
            .await
            .unwrap();
        let text = std::fs::read_to_string(workspace_root().join("baseline/gdpr-export-demo.json"))
            .unwrap();
        let expected: Value = serde_json::from_str(&text).unwrap();
        let modules = expected["modules"].as_object().unwrap().clone();
        let export = GdprService::new(pool.clone())
            .export(&subject, |_| async { Ok(modules) })
            .await
            .unwrap();
        let mut actual = serde_json::to_value(&export).unwrap();
        normalise(&mut actual);
        assert_eq!(actual["exportedAt"], json!(RUN), "exportedAt is the run's");
        assert_eq!(actual, expected, "the Rust export matches Nest's baseline");
        let pretty = normalise_text(&serde_json::to_string_pretty(&export).unwrap());
        assert_eq!(
            core_part(&pretty),
            core_part(&text),
            "the core part matches the baseline text, key order included"
        );
    })
    .await;
}
