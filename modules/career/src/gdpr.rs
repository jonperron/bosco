//! The module's GDPR hooks (`gdpr.ts`): one export and one erasure for every slice.

use bosco_contract::{CoreContract, ModuleDatabase, ModuleError, PersonId};
use serde_json::{Value, json};
use sqlx::PgConnection;

use crate::{growth_gdpr, objectives, one_on_ones_gdpr};

/// Career path edit traces, readable 1:1s, objectives and growth records, under Nest's section
/// keys (`gdpr.ts` spreads each slice into one object).
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Value, ModuleError> {
    let mut sections = growth_gdpr::export_career_paths(person, db.pool()).await?;
    let one_on_ones = one_on_ones_gdpr::export(person, core, db).await?;
    sections.insert("oneOnOnes".to_owned(), json!(one_on_ones));
    let objectives = objectives::load(db.pool(), person.0, None).await?;
    sections.insert("objectives".to_owned(), json!(objectives));
    sections.extend(growth_gdpr::export_training_plan(person, db.pool()).await?);
    Ok(Value::Object(sections))
}

/// The person's objectives, 1:1s and growth records go, their name leaves the career paths; in
/// Nest's order. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), ModuleError> {
    objectives::erase(person, &mut *connection).await?;
    one_on_ones_gdpr::erase(person, &mut *connection).await?;
    growth_gdpr::erase_training_plan(person, &mut *connection).await?;
    growth_gdpr::erase_career_traces(person, connection).await?;
    Ok(())
}
