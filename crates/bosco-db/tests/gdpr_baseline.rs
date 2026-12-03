//! The core part of the R0 GDPR baseline (`baseline/gdpr-export-demo.json`, written by Nest's
//! `apps/api/test/baseline/baseline.integration.test.ts`): the same seed person, exported by the
//! seeded manager through `read_person_core_export`, must give the same core rows.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use bosco_db::person_export::read_person_core_export;
use common::{read_repo_file, seed_with_nest, with_migrated_pool};
use serde_json::{Value, json};
use time::{OffsetDateTime, UtcOffset};
use uuid::{Uuid, uuid};

/// The seeded manager (the local account's person in the Nest run) and seed person 4.
const MANAGER: Uuid = uuid!("00000000-0000-4000-8000-000100000000");
const EXPORTED: Uuid = uuid!("00000000-0000-4000-8000-000100000004");

/// Like Nest's `normaliseExport`: a time written by the run, not the seed, is a placeholder.
fn timestamp(at: OffsetDateTime) -> Value {
    let seed_cutoff = OffsetDateTime::from_unix_timestamp(1_767_225_600).unwrap(); // 2026-01-01Z
    if at >= seed_cutoff {
        return json!("<timestamp of the run>");
    }
    let at = at.to_offset(UtcOffset::UTC);
    json!(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        at.millisecond()
    ))
}

fn optional(at: Option<OffsetDateTime>) -> Value {
    at.map_or(Value::Null, timestamp)
}

#[tokio::test]
async fn the_core_export_of_the_seed_matches_the_r0_baseline() {
    with_migrated_pool(|pool, url| async move {
        seed_with_nest(&url);
        let export = read_person_core_export(&pool, MANAGER, EXPORTED)
            .await
            .unwrap()
            .expect("the seeded manager manages person 4");
        let account = export.account.map(|account| {
            json!({
                "id": account.id,
                "email": account.email,
                "displayName": account.display_name,
                "createdAt": timestamp(account.created_at),
                "updatedAt": timestamp(account.updated_at),
            })
        });
        let actual = json!({
            "person": {
                "id": export.person.id,
                "displayName": export.person.display_name,
                "email": export.person.email,
                "createdAt": timestamp(export.person.created_at),
                "updatedAt": timestamp(export.person.updated_at),
            },
            "account": account,
            "managerAttachments": export.manager_attachments.iter().map(|a| json!({
                "managerId": a.manager_id,
                "startedAt": timestamp(a.started_at),
                "endedAt": optional(a.ended_at),
            })).collect::<Vec<_>>(),
            "teamMemberships": export.team_memberships.iter().map(|m| json!({
                "teamId": m.team_id,
                "teamName": m.team_name,
                "startedAt": timestamp(m.started_at),
                "endedAt": optional(m.ended_at),
            })).collect::<Vec<_>>(),
            "ownedTeams": export.owned_teams.iter().map(|t| json!({
                "id": t.id,
                "name": t.name,
                "createdAt": timestamp(t.created_at),
            })).collect::<Vec<_>>(),
            "auditEntries": export.audit_entries.iter().map(|e| json!({
                "occurredAt": timestamp(e.occurred_at),
                "action": e.action,
                "actorPersonId": e.actor_person_id,
                "subjectPersonId": e.subject_person_id,
                "module": e.module,
                "purpose": e.purpose,
            })).collect::<Vec<_>>(),
        });
        let mut expected: Value =
            serde_json::from_str(&read_repo_file("baseline/gdpr-export-demo.json")).unwrap();
        // Added by the API (R4): the time of the export and the module sections.
        let fields = expected.as_object_mut().unwrap();
        fields
            .remove("exportedAt")
            .expect("the baseline has exportedAt");
        fields.remove("modules").expect("the baseline has modules");
        assert_eq!(actual, expected);
    })
    .await;
}
