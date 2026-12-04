//! The module's GDPR hooks (`gdpr.ts`): one export and one erasure for every slice.
//! shortcut: the career-path and training-plan slices join in lot R5 step 4b; the module is not
//! registered before step 4c, so no install runs these hooks without them.

use bosco_contract::{CoreContract, ModuleDatabase, ModuleError, PersonId};
use serde_json::{Value, json};
use sqlx::PgConnection;

use crate::{objectives, one_on_ones_gdpr};

/// Readable 1:1s and objectives, under Nest's section keys.
pub async fn export(
    person: PersonId,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<Value, ModuleError> {
    let one_on_ones = one_on_ones_gdpr::export(person, core, db).await?;
    let objectives = objectives::load(db.pool(), person.0, None).await?;
    Ok(json!({ "oneOnOnes": one_on_ones, "objectives": objectives }))
}

/// The person's objectives and 1:1s go, in Nest's order. Idempotent.
pub async fn erase(person: PersonId, connection: &mut PgConnection) -> Result<(), ModuleError> {
    objectives::erase(person, &mut *connection).await?;
    one_on_ones_gdpr::erase(person, connection).await?;
    Ok(())
}
