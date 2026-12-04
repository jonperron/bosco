//! The training plan request and response shapes (`training-plan.dto.ts`: training item, team
//! pool), as Nest's contract lists them, with the request bodies' class-validator rules.

use bosco_contract::http::{HttpError, JsonFields, collect};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use utoipa::openapi::schema::{SchemaFormat, SchemaType};
use utoipa::openapi::{ObjectBuilder, Type};
use uuid::Uuid;

use crate::body;
use crate::one_on_ones_routes::number;

pub const TITLE_MAX_LENGTH: usize = 200;
pub const WHEN_MAX_LENGTH: usize = 100;
/// 10 million in the install's currency: far above any training cost or team pool.
pub const AMOUNT_MAX_CENTS: i64 = 1_000_000_000;
pub const YEAR_MIN: i64 = 2000;
pub const YEAR_MAX: i64 = 2100;
pub const TRAINING_TYPES: [&str; 4] = ["course", "conference", "mentoring", "on_the_job"];
pub const TRAINING_STATUSES: [&str; 3] = ["planned", "in_progress", "done"];

// Plain comments on the schema types: utoipa turns doc comments into descriptions. Field order
// is Nest's, which its `required` lists follow.

fn nullable_number() -> ObjectBuilder {
    ObjectBuilder::new().schema_type(SchemaType::from_iter([Type::Number, Type::Null]))
}

fn one_of(values: &'static [&'static str]) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(values.iter().copied()))
}

fn type_schema() -> ObjectBuilder {
    one_of(&TRAINING_TYPES)
}

fn status_schema() -> ObjectBuilder {
    one_of(&TRAINING_STATUSES)
}

fn year_schema() -> ObjectBuilder {
    number()
        .minimum(Some(YEAR_MIN))
        .maximum(Some(YEAR_MAX))
        .description(Some("Budget year."))
}

fn title_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length(Some(1))
        .max_length(Some(TITLE_MAX_LENGTH))
}

fn when_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .max_length(Some(WHEN_MAX_LENGTH))
        .description(Some("Free text."))
}

fn cost_schema() -> ObjectBuilder {
    nullable_number()
        .minimum(Some(0))
        .maximum(Some(AMOUNT_MAX_CENTS))
        .description(Some("In cents of BOSCO_CURRENCY; null: no cost."))
}

fn budget_team_schema() -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::String, Type::Null]))
        .format(Some(SchemaFormat::Custom("uuid".to_owned())))
        .description(Some(
            "The team pool the cost is charged to: one of your teams, or the one already stored. \
             Required with a cost, ignored without one; omitted, it keeps the stored team, else \
             defaults to the person's team when they are in exactly one of yours.",
        ))
}

fn allocated_body_schema() -> ObjectBuilder {
    number()
        .minimum(Some(0))
        .maximum(Some(AMOUNT_MAX_CENTS))
        .description(Some("In cents."))
}

fn allocated_schema() -> ObjectBuilder {
    nullable_number().description(Some("Null until you set it."))
}

fn spent_schema() -> ObjectBuilder {
    number().description(Some("Confirmed items done or in progress."))
}

fn planned_schema() -> ObjectBuilder {
    number().description(Some("Confirmed planned items."))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct TrainingItemResponse {
    #[schema(value_type = String, format = "uuid")]
    pub id: Uuid,
    #[schema(schema_with = number)]
    pub year: i32,
    pub title: String,
    #[serde(rename = "type")]
    #[schema(rename = "type", schema_with = type_schema)]
    pub kind: String,
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub competency_id: Option<Uuid>,
    pub when_text: String,
    #[schema(schema_with = nullable_number, required = true)]
    pub cost_cents: Option<i32>,
    #[schema(value_type = Option<String>, format = "uuid", required = true)]
    pub budget_team_id: Option<Uuid>,
    #[schema(schema_with = status_schema)]
    pub status: String,
    pub draft: bool,
}

// A whole training item: a write replaces every field.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct TrainingItemBody {
    #[schema(schema_with = year_schema)]
    pub year: i32,
    #[schema(schema_with = title_schema)]
    pub title: String,
    #[schema(rename = "type", schema_with = type_schema)]
    pub kind: &'static str,
    /// Skill.
    #[schema(value_type = Option<String>, format = "uuid")]
    pub competency_id: Option<Uuid>,
    #[schema(schema_with = when_schema, required = false)]
    pub when_text: String,
    #[schema(schema_with = cost_schema, required = false)]
    pub cost_cents: Option<i32>,
    // Omitted (None) differs from null (Some(None)): omitted keeps the stored team.
    #[schema(schema_with = budget_team_schema, required = false)]
    pub budget_team_id: Option<Option<Uuid>>,
    #[schema(schema_with = status_schema)]
    pub status: &'static str,
    /// Saved from the plan builder; false.
    #[schema(required = false)]
    pub draft: bool,
}

impl TrainingItemBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let names = [
            "year",
            "title",
            "type",
            "competencyId",
            "whenText",
            "costCents",
            "budgetTeamId",
            "status",
            "draft",
        ];
        let mut messages = fields.unknown(&names);
        let year = collect(
            &mut messages,
            body::integer("year", fields.get("year"), YEAR_MIN, YEAR_MAX),
        );
        let title = body::text("title", fields.get("title"), TITLE_MAX_LENGTH, true, true);
        let title = collect(&mut messages, title);
        let kind = collect(
            &mut messages,
            body::one_of("type", fields.get("type"), &TRAINING_TYPES),
        );
        let competency = optional(fields.get("competencyId"), |value| {
            body::uuid("competencyId", value)
        });
        let competency_id = collect(&mut messages, competency);
        // A missing whenText takes the DTO's default; a given one, even null, is validated.
        let when_text = match fields.get("whenText") {
            None => Some(String::new()),
            given => collect(
                &mut messages,
                body::text("whenText", given, WHEN_MAX_LENGTH, false, true),
            ),
        };
        let cost = optional(fields.get("costCents"), |value| {
            body::integer("costCents", value, 0, AMOUNT_MAX_CENTS)
        });
        let cost_cents = collect(&mut messages, cost);
        let budget_team_id = match fields.get("budgetTeamId") {
            None => Some(None),
            given => collect(
                &mut messages,
                optional(given, |value| body::uuid("budgetTeamId", value)),
            )
            .map(Some),
        };
        let status = collect(
            &mut messages,
            body::one_of("status", fields.get("status"), &TRAINING_STATUSES),
        );
        let draft = match fields.get("draft") {
            None => Some(false),
            given => collect(&mut messages, body::boolean("draft", given)),
        };
        match (
            year,
            title,
            kind,
            competency_id,
            when_text,
            cost_cents,
            budget_team_id,
            status,
            draft,
        ) {
            (
                Some(year),
                Some(title),
                Some(kind),
                Some(competency_id),
                Some(when_text),
                Some(cost_cents),
                Some(budget_team_id),
                Some(status),
                Some(draft),
            ) if messages.is_empty() => Ok(Self {
                year,
                title,
                kind,
                competency_id,
                when_text,
                cost_cents,
                budget_team_id,
                status,
                draft,
            }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

/// `@IsOptional()` then `rule`: a missing or null field is null.
fn optional<T>(
    value: Option<&Value>,
    rule: impl FnOnce(Option<&Value>) -> body::Field<T>,
) -> body::Field<Option<T>> {
    match value {
        None | Some(Value::Null) => Ok(None),
        given => rule(given).map(Some),
    }
}

#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct TeamBudgetBody {
    #[schema(schema_with = allocated_body_schema)]
    pub allocated_cents: i32,
}

impl TeamBudgetBody {
    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut messages = fields.unknown(&["allocatedCents"]);
        let allocated = body::integer(
            "allocatedCents",
            fields.get("allocatedCents"),
            0,
            AMOUNT_MAX_CENTS,
        );
        match collect(&mut messages, allocated) {
            Some(allocated_cents) if messages.is_empty() => Ok(Self { allocated_cents }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

// One team pool for one year: team totals only, never per person.
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct TeamBudgetResponse {
    #[schema(value_type = String, format = "uuid")]
    pub team_id: Uuid,
    #[schema(schema_with = number)]
    pub year: i32,
    /// BOSCO_CURRENCY, ISO 4217.
    pub currency: String,
    #[schema(schema_with = allocated_schema, required = true)]
    pub allocated_cents: Option<i32>,
    #[schema(schema_with = spent_schema)]
    pub spent_cents: i64,
    #[schema(schema_with = planned_schema)]
    pub planned_cents: i64,
}
