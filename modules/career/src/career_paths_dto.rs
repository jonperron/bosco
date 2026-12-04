//! The career path request and response shapes (`career-paths.dto.ts`), as Nest's contract lists
//! them, with the request bodies' class-validator rules.

use bosco_contract::JsTime;
use bosco_contract::http::{HttpError, JsonFields, collect};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa::openapi::ObjectBuilder;
use uuid::Uuid;

use crate::body;
use crate::career_paths::{COMPETENCIES_MAX, LEVELS_MAX};
use crate::one_on_ones_routes::number;

pub const NAME_MAX_LENGTH: usize = 200;
pub const HINT_MAX_LENGTH: usize = 500;
pub const DESCRIPTION_MAX_LENGTH: usize = 2_000;
// Plain comments on the schema types: utoipa turns doc comments into descriptions. Every
// response starts with its trace, as Nest's `TracedResponse` base class lists it first.

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct CareerLevelResponse {
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub edited_by: Option<Uuid>,
    #[schema(value_type = String, format = DateTime)]
    pub edited_at: JsTime,
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct CareerCompetencyResponse {
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub edited_by: Option<Uuid>,
    #[schema(value_type = String, format = DateTime)]
    pub edited_at: JsTime,
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    pub name: String,
    pub hint: String,
}

fn level_schema() -> ObjectBuilder {
    number().minimum(Some(1)).maximum(Some(5))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct CareerCellResponse {
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub edited_by: Option<Uuid>,
    #[schema(value_type = String, format = DateTime)]
    pub edited_at: JsTime,
    #[schema(value_type = String, format = "uuid")]
    pub level_id: Uuid,
    #[schema(value_type = String, format = "uuid")]
    pub competency_id: Uuid,
    #[schema(schema_with = level_schema)]
    pub expected_level: i16,
    pub description: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct CareerPathSummaryResponse {
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub edited_by: Option<Uuid>,
    #[schema(value_type = String, format = DateTime)]
    pub edited_at: JsTime,
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    pub name: String,
    #[schema(schema_with = number)]
    pub level_count: i64,
}

// A path and its matrix; the path's trace names the last change anywhere in it.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct CareerPathResponse {
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub edited_by: Option<Uuid>,
    #[schema(value_type = String, format = DateTime)]
    pub edited_at: JsTime,
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    pub name: String,
    /// In order, lowest first.
    pub levels: Vec<CareerLevelResponse>,
    /// In order.
    pub competencies: Vec<CareerCompetencyResponse>,
    /// The cells filled in so far.
    pub cells: Vec<CareerCellResponse>,
}

fn name(fields: &JsonFields, messages: &mut Vec<String>) -> Option<String> {
    let name = body::text("name", fields.get("name"), NAME_MAX_LENGTH, true, true);
    collect(messages, name)
}

#[derive(ToSchema)]
pub struct NameBody {
    #[schema(min_length = 1, max_length = 200)]
    name: String,
}

impl NameBody {
    pub fn parse(fields: &JsonFields) -> Result<String, HttpError> {
        let mut messages = fields.unknown(&["name"]);
        match name(fields, &mut messages) {
            Some(name) if messages.is_empty() => Ok(Self { name }.name),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

#[derive(ToSchema)]
pub struct CompetencyBody {
    #[schema(min_length = 1, max_length = 200)]
    pub name: String,
    /// Default empty.
    #[schema(max_length = 500, required = false)]
    pub hint: String,
}

impl CompetencyBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["name", "hint"]);
        let name = name(fields, &mut messages);
        // A missing hint takes the DTO's default; a given one, even null, is validated.
        let hint = match fields.get("hint") {
            None => Some(String::new()),
            given => collect(
                &mut messages,
                body::text("hint", given, HINT_MAX_LENGTH, false, true),
            ),
        };
        match (name, hint) {
            (Some(name), Some(hint)) if messages.is_empty() => Ok(Self { name, hint }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

/// `{ <field>: [uuid] }`: every id of the path once, in the new order.
fn id_list(fields: &JsonFields, field: &str, max: usize) -> Result<Vec<Uuid>, HttpError> {
    let mut messages = fields.unknown(&[field]);
    match collect(
        &mut messages,
        body::uuid_list(field, fields.get(field), max),
    ) {
        Some(ids) if messages.is_empty() => Ok(ids),
        _ => Err(HttpError::InvalidBody(messages)),
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct ReorderLevelsBody {
    /// Every level id of the path, once each, in the new order.
    #[schema(value_type = Vec<String>, format = "uuid", max_items = 20)]
    level_ids: Vec<Uuid>,
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct ReorderCompetenciesBody {
    /// Every competency id of the path, once each, in the new order.
    #[schema(value_type = Vec<String>, format = "uuid", max_items = 100)]
    competency_ids: Vec<Uuid>,
}

impl ReorderLevelsBody {
    pub fn parse(fields: &JsonFields) -> Result<Vec<Uuid>, HttpError> {
        let level_ids = id_list(fields, "levelIds", LEVELS_MAX)?;
        Ok(Self { level_ids }.level_ids)
    }
}

impl ReorderCompetenciesBody {
    pub fn parse(fields: &JsonFields) -> Result<Vec<Uuid>, HttpError> {
        let competency_ids = id_list(fields, "competencyIds", COMPETENCIES_MAX)?;
        Ok(Self { competency_ids }.competency_ids)
    }
}

fn level_body_schema() -> ObjectBuilder {
    level_schema().description(Some("1 learning, 5 sets the standard."))
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct CellBody {
    #[schema(schema_with = level_body_schema)]
    pub expected_level: i16,
    #[schema(max_length = 2000)]
    pub description: String,
}

impl CellBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["expectedLevel", "description"]);
        let level = body::integer("expectedLevel", fields.get("expectedLevel"), 1, 5);
        let level = collect(&mut messages, level);
        let description = body::text(
            "description",
            fields.get("description"),
            DESCRIPTION_MAX_LENGTH,
            false,
            true,
        );
        let description = collect(&mut messages, description);
        match (
            level.and_then(|level| i16::try_from(level).ok()),
            description,
        ) {
            (Some(expected_level), Some(description)) if messages.is_empty() => Ok(Self {
                expected_level,
                description,
            }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}
