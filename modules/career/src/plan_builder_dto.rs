//! The plan builder request and response shapes (`plan-builder.dto.ts`), as Nest's contract
//! lists them, with the gap query's and plan body's class-validator rules.

use std::borrow::Cow;

use bosco_contract::http::{HttpError, JsonFields, collect};
use serde::Serialize;
use serde_json::{Map, Value};
use utoipa::openapi::schema::{Schema, SchemaFormat, SchemaType};
use utoipa::openapi::{ObjectBuilder, RefOr, Type};
use utoipa::{PartialSchema, ToSchema};
use uuid::Uuid;

use crate::body::{self, Field};
use crate::growth_dto::SkillResponse;
use crate::one_on_ones_routes::ITEM_MAX_LENGTH;
use crate::training_dto::{TrainingItemBody, TrainingItemResponse};

/// Skills picked in one plan (openwiki/modules/career.md, 2.6 step 3).
pub const PICKS_MAX: usize = 4;
/// Training items added in one plan.
pub const PLAN_ITEMS_MAX: usize = 20;

// Plain comments on the schema types: utoipa turns doc comments into descriptions. Field order
// is Nest's: a response or body extends the gap query, so its fields come first.

fn uuid_schema(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .format(Some(SchemaFormat::Custom("uuid".to_owned())))
        .description(Some(description))
}

fn path_schema() -> ObjectBuilder {
    uuid_schema("The career path.")
}

fn current_schema() -> ObjectBuilder {
    uuid_schema("A level of the path: where the person is now.")
}

fn target_schema() -> ObjectBuilder {
    uuid_schema("A level of the path: the target, whose expected levels the gaps are measured to.")
}

fn nullable_number(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(SchemaType::from_iter([Type::Number, Type::Null]))
        .description(Some(description))
}

fn assessed_schema() -> ObjectBuilder {
    nullable_number("Null: not assessed.")
}

fn expected_schema() -> ObjectBuilder {
    nullable_number("At the target; null: not set.")
}

fn gap_schema() -> ObjectBuilder {
    nullable_number(
        "expectedLevel - min(selfLevel, managerLevel); null when the competency is not assessed \
         or has no expected level at the target. Only a positive gap can be picked.",
    )
}

/// The gap query: a path and two of its levels.
pub struct GapQuery {
    pub path_id: Uuid,
    pub current_level_id: Uuid,
    pub target_level_id: Uuid,
}

impl GapQuery {
    const FIELDS: [&'static str; 3] = ["pathId", "currentLevelId", "targetLevelId"];

    /// `@Query() query: GapQuery`: a repeated key is an array, as Express's query parser makes it.
    pub fn parse_query(query: &[(String, String)]) -> Result<Self, HttpError> {
        let mut object = Map::new();
        for (name, value) in query {
            let value = Value::String(value.clone());
            match object.get_mut(name) {
                Some(Value::Array(values)) => values.push(value),
                Some(first) => *first = Value::Array(vec![first.take(), value]),
                None => {
                    object.insert(name.clone(), value);
                }
            }
        }
        let fields = serde_json::from_value::<JsonFields>(Value::Object(object))
            .map_err(|_| HttpError::MalformedJson)?;
        let mut messages = fields.unknown(&Self::FIELDS);
        match Self::fields(&fields, &mut messages) {
            Some(query) if messages.is_empty() => Ok(query),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }

    fn fields(fields: &JsonFields, messages: &mut Vec<String>) -> Option<Self> {
        let [path, current, target] = Self::FIELDS.map(|name| body::uuid(name, fields.get(name)));
        let path_id = collect(messages, path);
        let current_level_id = collect(messages, current);
        let target_level_id = collect(messages, target);
        Some(Self {
            path_id: path_id?,
            current_level_id: current_level_id?,
            target_level_id: target_level_id?,
        })
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct GapRowResponse {
    #[schema(value_type = String, format = "uuid")]
    pub competency_id: Uuid,
    pub name: String,
    #[schema(schema_with = assessed_schema, required = true)]
    pub self_level: Option<i16>,
    #[schema(schema_with = assessed_schema, required = true)]
    pub manager_level: Option<i16>,
    #[schema(value_type = Option<String>, format = Date, required = true)]
    pub assessed_on: Option<String>,
    #[schema(schema_with = expected_schema, required = true)]
    pub expected_level: Option<i16>,
    #[schema(schema_with = gap_schema, required = true)]
    pub gap: Option<i16>,
    /// Self and manager levels differ by one or more.
    pub talk_it_through: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct GapResponse {
    #[schema(schema_with = path_schema)]
    pub path_id: Uuid,
    #[schema(schema_with = current_schema)]
    pub current_level_id: Uuid,
    #[schema(schema_with = target_schema)]
    pub target_level_id: Uuid,
    /// One per competency, in path order.
    pub rows: Vec<GapRowResponse>,
}

/// A training item added in the flow (Nest's `OmitType(TrainingItemBody, ['draft'])`): always
/// saved as a draft.
pub struct PlanTrainingItem(pub TrainingItemBody);

impl PartialSchema for PlanTrainingItem {
    fn schema() -> RefOr<Schema> {
        let mut schema = TrainingItemBody::schema();
        if let RefOr::T(Schema::Object(object)) = &mut schema {
            object.properties.retain(|name, _| name != "draft");
        }
        schema
    }
}

impl ToSchema for PlanTrainingItem {
    fn name() -> Cow<'static, str> {
        Cow::Borrowed("PlanTrainingItem")
    }
}

/// class-validator's `nestedValidation` message for a value that is not an object.
const NOT_NESTED: &str =
    "each value in nested property trainingItems must be either object or array";

impl PlanTrainingItem {
    /// Nested validation of one object: its messages prefixed with `prefix` (Nest's
    /// `mapChildrenToValidationErrors` path, `trainingItems.<index>.` in an array).
    fn parse(prefix: &str, item: &serde_json::Map<String, Value>) -> Field<Self> {
        let fields =
            serde_json::from_value::<JsonFields>(Value::Object(item.clone())).unwrap_or_default();
        let mut messages = fields.get("draft").map_or_else(Vec::new, |_| {
            vec!["property draft should not exist".to_owned()]
        });
        let parsed = match TrainingItemBody::parse(&fields) {
            Ok(parsed) => Some(parsed),
            Err(HttpError::InvalidBody(found)) => {
                messages.extend(found);
                None
            }
            Err(_) => None,
        };
        match parsed {
            Some(mut parsed) if messages.is_empty() => {
                parsed.draft = true;
                Ok(Self(parsed))
            }
            _ => Err(messages
                .into_iter()
                .map(|message| format!("{prefix}{message}"))
                .collect()),
        }
    }
}

/// `@IsArray() @ArrayMaxSize(PLAN_ITEMS_MAX) @ValidateNested({ each: true })`, flattened as
/// Nest's `ValidationPipe` does: once a nested value has messages, only those are answered (the
/// property's own constraints are dropped); a non-object element answers [`NOT_NESTED`] after
/// the property name.
fn training_items(value: Option<&Value>) -> Field<Vec<PlanTrainingItem>> {
    let too_many = format!("trainingItems must contain no more than {PLAN_ITEMS_MAX} elements");
    let not_array = || {
        vec![
            too_many.clone(),
            "trainingItems must be an array".to_owned(),
        ]
    };
    let items = match value {
        Some(Value::Array(items)) => items,
        None => return Err(not_array()),
        // A lone object is validated as one item, without an index.
        Some(Value::Object(item)) => {
            return Err(PlanTrainingItem::parse("trainingItems.", item)
                .err()
                .unwrap_or_else(not_array));
        }
        Some(_) => {
            let mut messages = not_array();
            messages.push(NOT_NESTED.to_owned());
            return Err(messages);
        }
    };
    let mut messages = Vec::new();
    let mut parsed = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Value::Object(item) = item else {
            messages.push(format!("trainingItems.{NOT_NESTED}"));
            continue;
        };
        let prefix = format!("trainingItems.{index}.");
        if let Some(item) = collect(&mut messages, PlanTrainingItem::parse(&prefix, item)) {
            parsed.push(item);
        }
    }
    if messages.is_empty() && items.len() > PLAN_ITEMS_MAX {
        messages.push(too_many);
    }
    if messages.is_empty() {
        Ok(parsed)
    } else {
        Err(messages)
    }
}

/// `@Transform(lowercaseEach)`: Postgres returns ids in lowercase, so they are compared and
/// deduplicated in that form.
fn lowercase_each(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| match item {
                    Value::String(text) => Value::String(text.to_lowercase()),
                    other => other.clone(),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

// The plan, with the person's placement it writes: path, levels and target date.
#[derive(ToSchema)]
#[schema(rename_all = "camelCase")]
pub struct PlanBody {
    #[schema(schema_with = path_schema)]
    pub path_id: Uuid,
    #[schema(schema_with = current_schema)]
    pub current_level_id: Uuid,
    #[schema(schema_with = target_schema)]
    pub target_level_id: Uuid,
    // Required, nullable: an omitted key would silently clear a date set earlier.
    /// The placement's target date; null for none. The save writes the placement.
    #[schema(value_type = Option<String>, format = Date, required = true)]
    pub target_date: Option<String>,
    /// Competencies to grow, each with a positive gap; saved as draft skills.
    #[schema(value_type = Vec<String>, max_items = 4)]
    pub competency_ids: Vec<Uuid>,
    #[schema(max_items = 20)]
    pub training_items: Vec<PlanTrainingItem>,
    /// The agenda item added to the person's next 1:1 (encrypted).
    #[schema(min_length = 1, max_length = 500)]
    pub agenda_text: String,
}

impl PlanBody {
    pub fn gap_query(&self) -> GapQuery {
        GapQuery {
            path_id: self.path_id,
            current_level_id: self.current_level_id,
            target_level_id: self.target_level_id,
        }
    }

    pub fn parse(fields: &JsonFields) -> Result<Self, HttpError> {
        let mut names = GapQuery::FIELDS.to_vec();
        names.extend(["targetDate", "competencyIds", "trainingItems", "agendaText"]);
        let mut messages = fields.unknown(&names);
        let query = GapQuery::fields(fields, &mut messages);
        let target_date = match fields.get("targetDate") {
            Some(Value::Null) => Some(None),
            given => collect(&mut messages, body::day("targetDate", given).map(Some)),
        };
        let lowered = fields.get("competencyIds").map(lowercase_each);
        let picks = body::uuid_list("competencyIds", lowered.as_ref(), PICKS_MAX);
        let competency_ids = collect(&mut messages, picks);
        let items = collect(&mut messages, training_items(fields.get("trainingItems")));
        let text = body::text(
            "agendaText",
            fields.get("agendaText"),
            ITEM_MAX_LENGTH,
            true,
            true,
        );
        let agenda_text = collect(&mut messages, text);
        match (query, target_date, competency_ids, items, agenda_text) {
            (
                Some(query),
                Some(target_date),
                Some(competency_ids),
                Some(items),
                Some(agenda_text),
            ) if messages.is_empty() => Ok(Self {
                path_id: query.path_id,
                current_level_id: query.current_level_id,
                target_level_id: query.target_level_id,
                target_date,
                competency_ids,
                training_items: items,
                agenda_text,
            }),
            _ => Err(HttpError::InvalidBody(messages)),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(rename_all = "camelCase")]
pub struct PlanResponse {
    pub skills: Vec<SkillResponse>,
    pub training_items: Vec<TrainingItemResponse>,
    /// The 1:1 the agenda item went to.
    #[schema(value_type = String, format = "uuid")]
    pub one_on_one_id: Uuid,
    #[schema(value_type = String, format = "uuid")]
    pub agenda_item_id: Uuid,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The messages of `training_items`; the expected ones were recorded from Nest's
    /// `ValidationPipe` on `plan-builder.dto.ts`.
    fn messages(value: Option<Value>) -> Vec<String> {
        training_items(value.as_ref()).err().unwrap_or_default()
    }

    const NOT_ARRAY: [&str; 2] = [
        "trainingItems must contain no more than 20 elements",
        "trainingItems must be an array",
    ];

    #[test]
    fn a_missing_list_answers_the_array_constraints() {
        assert_eq!(messages(None), NOT_ARRAY, "missing");
    }

    #[test]
    fn a_scalar_or_null_also_answers_the_nested_constraint() {
        for value in [json!(null), json!("x"), json!(3)] {
            let mut expected = NOT_ARRAY.map(str::to_owned).to_vec();
            expected.push(NOT_NESTED.to_owned());
            assert_eq!(messages(Some(value.clone())), expected, "{value}");
        }
    }

    #[test]
    fn each_non_object_element_answers_the_nested_constraint_after_the_property() {
        let nested = format!("trainingItems.{NOT_NESTED}");
        assert_eq!(
            messages(Some(json!(["x", null]))),
            [nested.clone(), nested],
            "two scalars"
        );
    }

    #[test]
    fn element_messages_keep_their_order_and_drop_the_size_constraint() {
        let found = messages(Some(json!([{}, 3])));
        assert_eq!(
            found.first().map(String::as_str),
            Some("trainingItems.0.year must not be greater than 2100"),
            "first: {found:?}"
        );
        assert_eq!(
            found.last(),
            Some(&format!("trainingItems.{NOT_NESTED}")),
            "last: {found:?}"
        );
        let strings = messages(Some(json!(vec!["x"; 21])));
        assert_eq!(strings.len(), 21, "one per element, no size: {strings:?}");
    }

    #[test]
    fn a_lone_object_is_validated_as_an_item_without_an_index() {
        let found = messages(Some(json!({ "draft": true })));
        assert_eq!(
            found.first().map(String::as_str),
            Some("trainingItems.property draft should not exist"),
            "invalid: {found:?}"
        );
        let valid = json!({ "year": 2026, "title": "t", "type": "course", "status": "planned" });
        assert_eq!(messages(Some(valid)), NOT_ARRAY, "valid object");
    }
}
