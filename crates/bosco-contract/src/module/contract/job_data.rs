//! What a module may put in a job's `data`: no text at all. A person's erasure finds their jobs
//! by id (any string value equal to their UUID), so free text there would outlive it.

use serde_json::Value;
use uuid::Uuid;

/// Longest object key, in bytes.
const MAX_KEY_LENGTH: usize = 64;

/// Whether `data` holds only numbers, booleans, null and hyphenated UUID strings, under keys
/// that are short ASCII identifiers (letters, digits, `_`; a letter first).
// shortcut: a number (a phone number, a birth date) or a one-word key can still carry personal
// data; upgrade to a declared schema per job if a module needs richer data.
pub(super) fn holds_ids_only(data: &Value) -> bool {
    match data {
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
        // 36 bytes rules out the simple, braced and urn forms try_parse also takes: erasure
        // compares the hyphenated one (case-insensitively).
        Value::String(text) => text.len() == 36 && Uuid::try_parse(text).is_ok(),
        Value::Array(items) => items.iter().all(holds_ids_only),
        Value::Object(fields) => fields
            .iter()
            .all(|(key, value)| is_identifier(key) && holds_ids_only(value)),
    }
}

fn is_identifier(key: &str) -> bool {
    key.len() <= MAX_KEY_LENGTH
        && key.starts_with(|first: char| first.is_ascii_alphabetic())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PERSON: &str = "0b6f7e8a-5a3c-4d2e-9f1b-2c3d4e5f6a7b";

    #[test]
    fn accepts_ids_numbers_booleans_and_null_at_any_depth() {
        let upper = PERSON.to_uppercase();
        for data in [
            json!({}),
            json!({ "personId": PERSON, "managerId": null }),
            json!({ "count": 3, "ratio": 0.5, "done": true, "people": [PERSON, upper] }),
            json!({ "outer": { "inner": [[PERSON], { "n_2": -1 }] } }),
        ] {
            assert!(holds_ids_only(&data), "accepted: {data}");
        }
    }

    #[test]
    fn refuses_any_other_string_at_any_depth() {
        for data in [
            json!({ "name": "Ada Lovelace" }),
            json!({ "personId": "" }),
            json!({ "outer": { "inner": [PERSON, "ada@example.test"] } }),
            json!({ "list": [[["note"]]] }),
            // Other UUID spellings: erasure matches the hyphenated form only.
            json!({ "personId": PERSON.replace('-', "") }),
            json!({ "personId": format!("{{{PERSON}}}") }),
            json!({ "personId": format!("urn:uuid:{PERSON}") }),
        ] {
            assert!(!holds_ids_only(&data), "refused: {data}");
        }
    }

    #[test]
    fn refuses_keys_that_are_not_short_identifiers() {
        let long = "k".repeat(MAX_KEY_LENGTH + 1);
        for data in [
            json!({ "Ada Lovelace": true }),
            json!({ "ada@example.test": 1 }),
            json!({ PERSON: true }),
            json!({ "": null }),
            json!({ "1st": null }),
            json!({ "nested": { "née": 1 } }),
            json!({ long: 1 }),
        ] {
            assert!(!holds_ids_only(&data), "refused: {data}");
        }
        let longest = "k".repeat(MAX_KEY_LENGTH);
        assert!(holds_ids_only(&json!({ longest: 1 })), "64-byte key");
    }
}
