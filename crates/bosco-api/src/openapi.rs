//! The OpenAPI document of the Rust API (utoipa, OpenAPI 3.1), with the same `info` and
//! security scheme as `apps/api/src/openapi.ts`. It is the source of the committed
//! `apps/api/openapi.json` (`src/bin/openapi.rs`), which `tests/openapi_contract.rs` checks.

use serde_json::{Value, json};
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::openapi::{ContactBuilder, InfoBuilder, LicenseBuilder, OpenApi as Document};
use utoipa::{Modify, OpenApi};

#[derive(OpenApi)]
#[openapi(
    paths(
        crate::health::get_health,
        crate::auth::login,
        crate::auth::callback,
        crate::session::routes::me,
        crate::session::routes::logout,
        crate::session::routes::logout_everywhere,
        crate::people::list,
        crate::people::create,
        crate::people::read,
        crate::people::update,
        crate::teams::list,
        crate::teams::create,
        crate::teams::read,
        crate::teams::rename,
        crate::teams::add_member,
        crate::teams::end_membership,
        crate::people_import::import_csv,
        crate::people_import::hand_over,
        crate::gdpr::export,
        crate::gdpr::erase::erase,
        crate::manager_keys::status,
        crate::manager_keys::create,
        crate::modules::list,
    ),
    // Referenced through `schema_with`, which utoipa does not follow to collect it.
    components(schemas(
        crate::session::routes::ModeName,
        crate::gdpr::schema::ExportedAccountSchema,
    )),
    modifiers(&NestContract)
)]
struct ApiDoc;

/// Rewrites what the derive fills from Cargo metadata to the values Nest declares.
struct NestContract;

impl Modify for NestContract {
    fn modify(&self, openapi: &mut Document) {
        openapi.info = InfoBuilder::new()
            .title("Bosco API")
            .description(Some("The socle v0 API: identity, access control, modules."))
            .version("0.0")
            .license(Some(
                LicenseBuilder::new()
                    .name("Apache-2.0")
                    .url(Some("https://www.apache.org/licenses/LICENSE-2.0"))
                    .build(),
            ))
            .contact(Some(ContactBuilder::new().build()))
            .build();
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "cookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new("__Host-bosco_session"))),
        );
    }
}

/// The document served at `/api/docs-json` when `API_DOCS_ENABLED` is on.
pub fn document() -> Result<Value, serde_json::Error> {
    // Each registered module's routes, under its mount point: `/api/modules/<name>`, and
    // `/api/public/modules/<name>` or `/api/ingest/modules/<name>` for its public or ingest part.
    document_with(vec![
        (
            "/api/modules/career",
            bosco_module_career::CareerApi::openapi(),
        ),
        (
            "/api/modules/example-notes",
            bosco_module_example_notes::NotesApi::openapi(),
        ),
        (
            "/api/modules/surveys",
            bosco_module_surveys::SurveysApi::openapi(),
        ),
        (
            "/api/public/modules/surveys",
            bosco_module_surveys::SurveysPublicApi::openapi(),
        ),
        (
            "/api/modules/tasks",
            bosco_module_tasks::TasksApi::openapi(),
        ),
        (
            "/api/modules/budget",
            bosco_module_budget::BudgetApi::openapi(),
        ),
        ("/api/modules/dora", bosco_module_dora::DoraApi::openapi()),
        (
            "/api/ingest/modules/dora",
            bosco_module_dora::DoraIngestApi::openapi(),
        ),
        (
            "/api/modules/feeds",
            bosco_module_feeds::FeedsApi::openapi(),
        ),
    ])
}

/// The document with `modules` (mount point, the module's part) nested.
pub fn document_with(
    modules: Vec<(&str, utoipa::openapi::OpenApi)>,
) -> Result<Value, serde_json::Error> {
    let api = modules
        .into_iter()
        .fold(ApiDoc::openapi(), |api, (mount, module)| {
            api.nest(mount, module)
        });
    let mut document = serde_json::to_value(api)?;
    // Nest's swagger always lists both, empty; utoipa leaves an empty list out.
    if let Some(root) = document.as_object_mut() {
        for key in ["servers", "tags"] {
            root.entry(key).or_insert_with(|| json!([]));
        }
    }
    if let Some(schemas) = document.pointer_mut("/components/schemas") {
        nullable_as_nest(schemas);
    }
    let operations = document
        .get_mut("paths")
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(|paths| paths.values_mut())
        .filter_map(Value::as_object_mut)
        .flat_map(|item| item.values_mut())
        .filter_map(Value::as_object_mut);
    for operation in operations {
        // Nest lists `parameters: []` on every operation, even one without parameters.
        operation.entry("parameters").or_insert_with(|| json!([]));
        // OpenAPI 3.1 requires a response description; utoipa drops an empty one.
        let responses = operation
            .get_mut("responses")
            .and_then(Value::as_object_mut)
            .into_iter()
            .flat_map(|responses| responses.values_mut())
            .filter_map(Value::as_object_mut);
        for response in responses {
            response.entry("description").or_insert_with(|| json!(""));
        }
    }
    Ok(document)
}

/// Nest's contract is OpenAPI 3.0: a nullable type is `type: T` plus `nullable: true`, where 3.1
/// (utoipa) writes `type: [T, "null"]`.
fn nullable_as_nest(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let nullable_type = match object.get("type") {
                Some(Value::Array(types)) if types.len() == 2 && types.contains(&json!("null")) => {
                    types.iter().find(|kind| **kind != json!("null")).cloned()
                }
                _ => None,
            };
            if let Some(kind) = nullable_type {
                object.insert("type".to_owned(), kind);
                object.insert("nullable".to_owned(), json!(true));
            }
            object.values_mut().for_each(nullable_as_nest);
        }
        Value::Array(items) => items.iter_mut().for_each(nullable_as_nest),
        _ => {}
    }
}
