//! Core events and module jobs on the job queue (`bosco_db::jobs`, lot R6; replaces Nest's
//! pg-boss `ModuleJobs.publish` and `enqueue`). The runner ([`crate::jobs`]) runs them.
//!
//! Ids are stored as bare, lowercase JSON strings: a person's erasure finds and deletes the job
//! rows whose data holds their id that way.

use bosco_db::jobs::{self, JobError, JobKind, NewJob};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::module::{CoreEvent, ModuleManifest};
use crate::people::PersonHandedOver;

/// Runs allowed for a module's work: the first and 3 retries (Nest's `retryLimit: 3`).
pub const MODULE_MAX_ATTEMPTS: i32 = 4;

/// `person.handed-over`, the name the event is stored under.
pub const PERSON_HANDED_OVER: &str = "person.handed-over";

/// A module's queue (Nest's `moduleQueue`).
pub fn module_queue(module: &str) -> String {
    format!("bosco-module.{module}")
}

/// The queues `person.handed-over` goes to: one per enabled module whose manifest handles it,
/// in the order `BOSCO_MODULES` names them.
pub fn person_handed_over_queues<'a>(
    enabled: impl IntoIterator<Item = &'a ModuleManifest>,
) -> Vec<String> {
    enabled
        .into_iter()
        .filter(|manifest| manifest.events.contains(&CoreEvent::PersonHandedOver))
        .map(|manifest| module_queue(manifest.name))
        .collect()
}

/// The event's data, as Nest's `CoreEvents['person.handed-over']`.
fn person_handed_over_data(event: &PersonHandedOver) -> Value {
    json!({
        "personId": event.person_id.to_string(),
        "previousManagerId": event.previous_manager_id.to_string(),
        "newManagerId": event.new_manager_id.to_string(),
    })
}

/// The event back from its stored data; `None` when it is malformed.
pub(crate) fn parse_person_handed_over(data: &Value) -> Option<PersonHandedOver> {
    let id = |key: &str| Uuid::parse_str(data.get(key)?.as_str()?).ok();
    Some(PersonHandedOver {
        person_id: id("personId")?,
        previous_manager_id: id("previousManagerId")?,
        new_manager_id: id("newManagerId")?,
    })
}

/// Queues `person.handed-over` on each of `queues` inside `tx`, the handover's transaction: a
/// rolled back handover queues nothing. The handlers get the previous manager's contract.
pub async fn publish_person_handed_over(
    tx: &mut Transaction<'_, Postgres>,
    queues: &[String],
    event: &PersonHandedOver,
) -> Result<(), JobError> {
    let data = person_handed_over_data(event);
    for queue in queues {
        let job = NewJob {
            queue,
            kind: JobKind::Event,
            name: PERSON_HANDED_OVER,
            manager_id: Some(event.previous_manager_id),
            data: &data,
            max_attempts: MODULE_MAX_ATTEMPTS,
            delay: std::time::Duration::ZERO,
        };
        jobs::enqueue(tx, &job).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_the_event_as_nest_and_reads_it_back() {
        let id = |n: u128| Uuid::from_u128(n);
        let event = PersonHandedOver {
            person_id: id(1),
            previous_manager_id: id(2),
            new_manager_id: id(3),
        };
        let data = person_handed_over_data(&event);
        assert_eq!(
            data,
            json!({
                "personId": "00000000-0000-0000-0000-000000000001",
                "previousManagerId": "00000000-0000-0000-0000-000000000002",
                "newManagerId": "00000000-0000-0000-0000-000000000003",
            }),
            "bare lowercase strings"
        );
        assert_eq!(parse_person_handed_over(&data), Some(event), "round trip");
        for malformed in [
            json!({}),
            json!({"personId": 1, "previousManagerId": id(2), "newManagerId": id(3)}),
            json!({"personId": "x", "previousManagerId": id(2), "newManagerId": id(3)}),
            json!([]),
        ] {
            assert_eq!(parse_person_handed_over(&malformed), None, "{malformed}");
        }
    }
}
