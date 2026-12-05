//! The OpenAPI schemas of the export, as the removed Nest API's `person-export.dto.ts` declared
//! them. The body itself is `bosco_contract::gdpr::PersonExport`; these types only describe it,
//! and the committed `apps/api/openapi.json` pins them (`tests/openapi_contract.rs`). Plain
//! comments on the types and fields the contract does not describe: utoipa turns doc comments
//! into descriptions.

#![allow(dead_code)] // Never built: they exist for their schema.

use serde::Serialize;
use utoipa::ToSchema;
use utoipa::openapi::schema::{AdditionalProperties, AllOfBuilder, SchemaType};
use utoipa::openapi::{ObjectBuilder, Ref, Schema, Type};

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ExportedPerson)]
pub struct ExportedPersonSchema {
    #[schema(format = "uuid")]
    id: String,
    display_name: String,
    email: String,
    #[schema(format = "date-time")]
    created_at: String,
    #[schema(format = "date-time")]
    updated_at: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ExportedAccount)]
pub struct ExportedAccountSchema {
    #[schema(format = "uuid")]
    id: String,
    email: String,
    display_name: String,
    #[schema(format = "date-time")]
    created_at: String,
    #[schema(format = "date-time")]
    updated_at: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ExportedAttachment)]
pub struct ExportedAttachmentSchema {
    #[schema(format = "uuid")]
    manager_id: String,
    #[schema(format = "date-time")]
    started_at: String,
    #[schema(format = "date-time", required = true)]
    ended_at: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ExportedMembership)]
pub struct ExportedMembershipSchema {
    #[schema(format = "uuid")]
    team_id: String,
    /// Null unless you own the team.
    #[schema(required = true)]
    team_name: Option<String>,
    #[schema(format = "date-time")]
    started_at: String,
    #[schema(format = "date-time", required = true)]
    ended_at: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ExportedTeam)]
pub struct ExportedTeamSchema {
    #[schema(format = "uuid")]
    id: String,
    name: String,
    #[schema(format = "date-time")]
    created_at: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = ExportedAuditEntry)]
pub struct ExportedAuditEntrySchema {
    #[schema(format = "date-time")]
    occurred_at: String,
    action: String,
    #[schema(format = "uuid", required = true)]
    actor_person_id: Option<String>,
    #[schema(format = "uuid", required = true)]
    subject_person_id: Option<String>,
    #[schema(required = true)]
    module: Option<String>,
    #[schema(required = true)]
    purpose: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PersonExportResponse {
    #[schema(format = "date-time")]
    exported_at: String,
    person: ExportedPersonSchema,
    #[schema(schema_with = account_schema, required = true)]
    account: Option<ExportedAccountSchema>,
    manager_attachments: Vec<ExportedAttachmentSchema>,
    team_memberships: Vec<ExportedMembershipSchema>,
    /// Filled only when you export yourself.
    owned_teams: Vec<ExportedTeamSchema>,
    /// Entries about the person; by them too when you export yourself.
    audit_entries: Vec<ExportedAuditEntrySchema>,
    #[schema(schema_with = modules_schema)]
    modules: (),
}

/// Nest wraps a nullable reference in `allOf`; `openapi::document` writes the null as
/// `nullable: true`.
fn account_schema() -> Schema {
    AllOfBuilder::new()
        .item(Ref::from_schema_name("ExportedAccount"))
        .schema_type(SchemaType::from_iter([Type::Object, Type::Null]))
        .build()
        .into()
}

fn modules_schema() -> Schema {
    ObjectBuilder::new()
        .schema_type(Type::Object)
        .additional_properties(Some(AdditionalProperties::FreeForm(true)))
        .description(Some("What each enabled module returns, by module name."))
        .build()
        .into()
}
