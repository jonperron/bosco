//! The OpenAPI document of the Rust API (utoipa, OpenAPI 3.1), with the same `info` and
//! security scheme as `apps/api/src/openapi.ts`. It grows as routes are ported;
//! `tests/openapi_contract.rs` compares it with the committed `apps/api/openapi.json`.

use serde_json::{Value, json};
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::openapi::{ContactBuilder, InfoBuilder, LicenseBuilder, OpenApi as Document};
use utoipa::{Modify, OpenApi};

#[derive(OpenApi)]
#[openapi(paths(crate::health::get_health), modifiers(&NestContract))]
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
    let mut document = serde_json::to_value(ApiDoc::openapi())?;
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
