//! The GDPR export document, serialised exactly as Nest's `PersonExportResponse`
//! (`apps/api/src/gdpr/person-export.dto.ts`): camelCase keys in Nest's order, uuids as lowercase
//! strings, times as JavaScript's `Date.toISOString()` (UTC, milliseconds, `Z`).

use bosco_db::person_export::{self as rows, PersonCoreExport};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use time::{OffsetDateTime, UtcOffset};
use uuid::Uuid;

/// A time as Nest writes it: `Date` keeps milliseconds, so the microseconds Postgres stores go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsTime(pub OffsetDateTime);

impl Serialize for JsTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let at = self.0.to_offset(UtcOffset::UTC);
        serializer.collect_str(&format_args!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            at.year(),
            u8::from(at.month()),
            at.day(),
            at.hour(),
            at.minute(),
            at.second(),
            at.millisecond(),
        ))
    }
}

/// Everything about one person that the exporting manager can read in clear: the core rows,
/// then what each module returned, by module name.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonExport {
    pub exported_at: JsTime,
    pub person: ExportedPerson,
    pub account: Option<ExportedAccount>,
    pub manager_attachments: Vec<ExportedAttachment>,
    pub team_memberships: Vec<ExportedMembership>,
    /// Filled only when the manager exports themselves.
    pub owned_teams: Vec<ExportedTeam>,
    /// Entries about the person; by them too when the manager exports themselves.
    pub audit_entries: Vec<ExportedAuditEntry>,
    pub modules: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedPerson {
    pub id: Uuid,
    pub display_name: String,
    pub email: String,
    pub created_at: JsTime,
    pub updated_at: JsTime,
}

/// The person's login account: no OIDC subject, no session, no key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedAccount {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub created_at: JsTime,
    pub updated_at: JsTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedAttachment {
    pub manager_id: Uuid,
    pub started_at: JsTime,
    pub ended_at: Option<JsTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedMembership {
    pub team_id: Uuid,
    /// `None` unless the exporting manager owns the team.
    pub team_name: Option<String>,
    pub started_at: JsTime,
    pub ended_at: Option<JsTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedTeam {
    pub id: Uuid,
    pub name: String,
    pub created_at: JsTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedAuditEntry {
    pub occurred_at: JsTime,
    pub action: String,
    pub actor_person_id: Option<Uuid>,
    pub subject_person_id: Option<Uuid>,
    pub module: Option<String>,
    pub purpose: Option<String>,
}

impl PersonExport {
    pub(crate) fn new(
        exported_at: OffsetDateTime,
        core: PersonCoreExport,
        modules: Map<String, Value>,
    ) -> Self {
        let rows::ExportedPerson {
            id,
            display_name,
            email,
            created_at,
            updated_at,
        } = core.person;
        Self {
            exported_at: JsTime(exported_at),
            person: ExportedPerson {
                id,
                display_name,
                email,
                created_at: JsTime(created_at),
                updated_at: JsTime(updated_at),
            },
            account: core.account.map(|account| ExportedAccount {
                id: account.id,
                email: account.email,
                display_name: account.display_name,
                created_at: JsTime(account.created_at),
                updated_at: JsTime(account.updated_at),
            }),
            manager_attachments: core
                .manager_attachments
                .into_iter()
                .map(|attachment| ExportedAttachment {
                    manager_id: attachment.manager_id,
                    started_at: JsTime(attachment.started_at),
                    ended_at: attachment.ended_at.map(JsTime),
                })
                .collect(),
            team_memberships: core
                .team_memberships
                .into_iter()
                .map(|membership| ExportedMembership {
                    team_id: membership.team_id,
                    team_name: membership.team_name,
                    started_at: JsTime(membership.started_at),
                    ended_at: membership.ended_at.map(JsTime),
                })
                .collect(),
            owned_teams: core
                .owned_teams
                .into_iter()
                .map(|team| ExportedTeam {
                    id: team.id,
                    name: team.name,
                    created_at: JsTime(team.created_at),
                })
                .collect(),
            audit_entries: core
                .audit_entries
                .into_iter()
                .map(|entry| ExportedAuditEntry {
                    occurred_at: JsTime(entry.occurred_at),
                    action: entry.action,
                    actor_person_id: entry.actor_person_id,
                    subject_person_id: entry.subject_person_id,
                    module: entry.module,
                    purpose: entry.purpose,
                })
                .collect(),
            modules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_serialises_like_javascript_to_iso_string() {
        // 2025-01-01T00:00:00.123456+02:00: UTC, microseconds dropped, as `Date` does.
        let at = OffsetDateTime::from_unix_timestamp_nanos(1_735_682_400_123_456_000)
            .unwrap()
            .to_offset(UtcOffset::from_hms(2, 0, 0).unwrap());
        assert_eq!(
            serde_json::to_value(JsTime(at)).unwrap(),
            Value::from("2024-12-31T22:00:00.123Z"),
            "UTC with milliseconds"
        );
    }
}
