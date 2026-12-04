//! The growth request and response shapes (`training-plan.dto.ts`: placement, assessment,
//! skill), as Nest's contract lists them, with the request bodies' class-validator rules.

use bosco_contract::http::{HttpError, JsonFields, collect};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use utoipa::openapi::ObjectBuilder;
use uuid::Uuid;

use crate::body::{self, Field};
use crate::one_on_ones_routes::number;

// Plain comments on the schema types: utoipa turns doc comments into descriptions. Field order
// is Nest's: a response extends its body, so the body's fields come first.

fn level(description: &str) -> ObjectBuilder {
    number()
        .minimum(Some(1))
        .maximum(Some(5))
        .description(Some(description))
}

fn self_level() -> ObjectBuilder {
    level("What the person said, as typed by you.")
}

fn manager_level() -> ObjectBuilder {
    level("Your own view.")
}

fn now_level() -> ObjectBuilder {
    level("Level now.")
}

fn target_level() -> ObjectBuilder {
    level("Level to reach.")
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct PlacementResponse {
    #[schema(value_type = String, format = "uuid")]
    pub path_id: Uuid,
    #[schema(value_type = String, format = "uuid")]
    pub current_level_id: Uuid,
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub target_level_id: Option<Uuid>,
    #[schema(value_type = Option<String>, format = Date, required = true)]
    pub target_date: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct AssessmentResponse {
    #[schema(schema_with = self_level)]
    pub self_level: i16,
    #[schema(schema_with = manager_level)]
    pub manager_level: i16,
    #[schema(format = Date)]
    pub assessed_on: String,
    #[schema(value_type = String, format = "uuid")]
    pub competency_id: Uuid,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct SkillResponse {
    #[schema(schema_with = now_level)]
    pub now_level: i16,
    #[schema(schema_with = target_level)]
    pub target_level: i16,
    /// Saved from the plan builder; false.
    #[schema(required = false)]
    pub draft: bool,
    #[schema(value_type = String, format = "uuid")]
    pub competency_id: Uuid,
}

/// `@IsOptional()` then `rule`: a missing or null field is null.
fn optional<T>(
    value: Option<&Value>,
    rule: impl FnOnce(Option<&Value>) -> Field<T>,
) -> Field<Option<T>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        given => rule(given).map(Some),
    }
}

/// `@IsInt() @Min(1) @Max(5)`.
fn level_field(fields: &JsonFields, name: &str, messages: &mut Vec<String>) -> Option<i16> {
    let level = collect(messages, body::integer(name, fields.get(name), 1, 5));
    level.and_then(|level| i16::try_from(level).ok())
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PlacementBody {
    #[schema(value_type = String, format = "uuid")]
    pub path_id: Uuid,
    /// A level of the path.
    #[schema(value_type = String, format = "uuid")]
    pub current_level_id: Uuid,
    /// Goal.
    #[schema(value_type = Option<String>, format = "uuid")]
    pub target_level_id: Option<Uuid>,
    #[schema(value_type = Option<String>, format = Date)]
    pub target_date: Option<String>,
}

impl PlacementBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let names = ["pathId", "currentLevelId", "targetLevelId", "targetDate"];
        let mut messages = fields.unknown(&names);
        let path_id = collect(&mut messages, body::uuid("pathId", fields.get("pathId")));
        let current = body::uuid("currentLevelId", fields.get("currentLevelId"));
        let current_level_id = collect(&mut messages, current);
        let target = optional(fields.get("targetLevelId"), |value| {
            body::uuid("targetLevelId", value)
        });
        let target_level_id = collect(&mut messages, target);
        let date = optional(fields.get("targetDate"), |value| {
            body::day("targetDate", value)
        });
        let target_date = collect(&mut messages, date);
        match (path_id, current_level_id, target_level_id, target_date) {
            (Some(path_id), Some(current_level_id), Some(target_level_id), Some(target_date))
                if messages.is_empty() =>
            {
                Ok(Self {
                    path_id,
                    current_level_id,
                    target_level_id,
                    target_date,
                })
            }
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct AssessmentBody {
    #[schema(schema_with = self_level)]
    pub self_level: i16,
    #[schema(schema_with = manager_level)]
    pub manager_level: i16,
    #[schema(format = Date)]
    pub assessed_on: String,
}

impl AssessmentBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["selfLevel", "managerLevel", "assessedOn"]);
        let self_level = level_field(fields, "selfLevel", &mut messages);
        let manager_level = level_field(fields, "managerLevel", &mut messages);
        let day = body::day("assessedOn", fields.get("assessedOn"));
        let assessed_on = collect(&mut messages, day);
        match (self_level, manager_level, assessed_on) {
            (Some(self_level), Some(manager_level), Some(assessed_on)) if messages.is_empty() => {
                Ok(Self {
                    self_level,
                    manager_level,
                    assessed_on,
                })
            }
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct SkillBody {
    #[schema(schema_with = now_level)]
    pub now_level: i16,
    #[schema(schema_with = target_level)]
    pub target_level: i16,
    /// Saved from the plan builder; false.
    #[schema(required = false)]
    pub draft: bool,
}

impl SkillBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["nowLevel", "targetLevel", "draft"]);
        let now_level = level_field(fields, "nowLevel", &mut messages);
        let target_level = level_field(fields, "targetLevel", &mut messages);
        // A missing draft takes the DTO's default; a given one, even null, is validated.
        let draft = match fields.get("draft") {
            None => Some(false),
            given => collect(&mut messages, body::boolean("draft", given)),
        };
        match (now_level, target_level, draft) {
            (Some(now_level), Some(target_level), Some(draft)) if messages.is_empty() => Ok(Self {
                now_level,
                target_level,
                draft,
            }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}
