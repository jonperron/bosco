//! Training items and team pools (`training.service.ts`). Items follow the person (their current
//! manager only, 404 otherwise); a team pool is its team manager's only. Spent and planned are
//! computed from the confirmed items on each read, never stored, and only as team totals. After
//! a handover, an item charged to a team the new manager does not manage keeps what counts in
//! that team's totals (409 training_charge_locked): a planned item may move to one of the
//! manager's own teams or go; a spent one stays. An item write holds the people lock
//! ([`begin_for_person`]), then its row, so none outlives the person's erasure.

use bosco_contract::{CoreContract, PersonId};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::career_paths::in_use;
use crate::errors::{
    BUDGET_TEAM_REQUIRED, COMPETENCY_NOT_FOUND, CareerError, TEAM_NOT_FOUND,
    TOO_MANY_TRAINING_ITEMS, TRAINING_CHARGE_LOCKED, TRAINING_ITEM_NOT_FOUND,
};
use crate::growth::competency_exists;
use crate::hold::begin_for_person;
use crate::objectives::needs_managed;
use crate::training_dto::{TeamBudgetResponse, TrainingItemBody, TrainingItemResponse};

/// Bounds what one person's training plan, and one read of it, can hold.
pub const TRAINING_ITEMS_MAX: i64 = 500;

macro_rules! item_columns {
    () => {
        "id, year, title, type, competency_id, when_text, cost_cents, budget_team_id, status, \
         draft"
    };
}

fn item(row: &PgRow) -> Result<TrainingItemResponse, sqlx::Error> {
    Ok(TrainingItemResponse {
        id: row.try_get("id")?,
        year: row.try_get("year")?,
        title: row.try_get("title")?,
        kind: row.try_get("type")?,
        competency_id: row.try_get("competency_id")?,
        when_text: row.try_get("when_text")?,
        cost_cents: row.try_get("cost_cents")?,
        budget_team_id: row.try_get("budget_team_id")?,
        status: row.try_get("status")?,
        draft: row.try_get("draft")?,
    })
}

/// The row values of an item write, checked by [`item_values`].
pub(crate) struct ItemValues {
    year: i32,
    title: String,
    kind: &'static str,
    competency_id: Option<Uuid>,
    when_text: String,
    cost_cents: Option<i32>,
    budget_team_id: Option<Uuid>,
    status: &'static str,
    draft: bool,
}

/// Money spent stays on the team that spent it: a confirmed item past `planned`.
fn is_spent(stored: &TrainingItemResponse) -> bool {
    !stored.draft && stored.status != "planned"
}

/// Whether a write names a team other than the stored one (omitted keeps the stored team).
fn is_moved(stored: &TrainingItemResponse, budget_team_id: Option<Option<Uuid>>) -> bool {
    budget_team_id.is_some_and(|team| team != stored.budget_team_id)
}

pub async fn list_items(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
) -> Result<Vec<TrainingItemResponse>, CareerError> {
    needs_managed(core, person).await?;
    let query = concat!(
        "select ",
        item_columns!(),
        " from training_item where person_id = $1 order by year desc, created_at, id"
    );
    let rows = sqlx::query(query).bind(person).fetch_all(db).await?;
    Ok(rows.iter().map(item).collect::<Result<_, _>>()?)
}

pub async fn create_item(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    body: &TrainingItemBody,
) -> Result<TrainingItemResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    let values = item_values(core, &mut tx, person, body, None).await?;
    let mut created = insert_training_items(&mut tx, person, &[values]).await?;
    tx.commit().await?;
    created.pop().ok_or(TRAINING_ITEM_NOT_FOUND)
}

/// Inserts checked items ([`item_values`]) for a person under the per-person cap (the plan
/// builder reuses it inside its transaction, opened with [`begin_for_person`]).
/// shortcut: concurrent creates can pass the cap by a few rows; lock a counter if it matters.
pub(crate) async fn insert_training_items(
    connection: &mut PgConnection,
    person: Uuid,
    values: &[ItemValues],
) -> Result<Vec<TrainingItemResponse>, CareerError> {
    let held: i64 = sqlx::query_scalar("select count(*) from training_item where person_id = $1")
        .bind(person)
        .fetch_one(&mut *connection)
        .await?;
    let adding = i64::try_from(values.len()).unwrap_or(i64::MAX);
    if held.saturating_add(adding) > TRAINING_ITEMS_MAX {
        return Err(TOO_MANY_TRAINING_ITEMS);
    }
    let mut created = Vec::with_capacity(values.len());
    for value in values {
        let row = sqlx::query(concat!(
            "insert into training_item (id, person_id, year, title, type, competency_id, \
             when_text, cost_cents, budget_team_id, status, draft) \
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) returning ",
            item_columns!()
        ))
        .bind(Uuid::new_v4())
        .bind(person)
        .bind(value.year)
        .bind(&value.title)
        .bind(value.kind)
        .bind(value.competency_id)
        .bind(&value.when_text)
        .bind(value.cost_cents)
        .bind(value.budget_team_id)
        .bind(value.status)
        .bind(value.draft)
        .fetch_one(&mut *connection)
        .await
        // A skill removed between the check and the write answers as missing.
        .map_err(|error| in_use(error, COMPETENCY_NOT_FOUND))?;
        created.push(item(&row)?);
    }
    Ok(created)
}

pub async fn update_item(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    id: Uuid,
    body: &TrainingItemBody,
) -> Result<TrainingItemResponse, CareerError> {
    let mut tx = begin_for_person(core, db, person).await?;
    let query = concat!(
        "select ",
        item_columns!(),
        " from training_item where id = $1 and person_id = $2 for update"
    );
    let stored = sqlx::query(query)
        .bind(id)
        .bind(person)
        .fetch_optional(&mut *tx)
        .await?;
    let stored = item(&stored.ok_or(TRAINING_ITEM_NOT_FOUND)?)?;
    if foreign_charge(core, &stored).await? {
        let recharge = body.cost_cents.is_some() && is_moved(&stored, body.budget_team_id);
        let changes_totals = body.cost_cents != stored.cost_cents
            || body.status != stored.status
            || body.year != stored.year
            || body.draft != stored.draft;
        if if recharge {
            is_spent(&stored)
        } else {
            changes_totals
        } {
            return Err(TRAINING_CHARGE_LOCKED);
        }
    }
    let values = item_values(core, &mut tx, person, body, stored.budget_team_id).await?;
    let row = sqlx::query(concat!(
        "update training_item set year = $3, title = $4, type = $5, competency_id = $6, \
         when_text = $7, cost_cents = $8, budget_team_id = $9, status = $10, draft = $11, \
         updated_at = now() where id = $1 and person_id = $2 returning ",
        item_columns!()
    ))
    .bind(id)
    .bind(person)
    .bind(values.year)
    .bind(&values.title)
    .bind(values.kind)
    .bind(values.competency_id)
    .bind(&values.when_text)
    .bind(values.cost_cents)
    .bind(values.budget_team_id)
    .bind(values.status)
    .bind(values.draft)
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| in_use(error, COMPETENCY_NOT_FOUND))?;
    tx.commit().await?;
    Ok(item(&row)?)
}

pub async fn remove_item(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    id: Uuid,
) -> Result<(), CareerError> {
    needs_managed(core, person).await?;
    let query = concat!(
        "select ",
        item_columns!(),
        " from training_item where id = $1 and person_id = $2"
    );
    let stored = sqlx::query(query)
        .bind(id)
        .bind(person)
        .fetch_optional(db)
        .await?;
    let stored = item(&stored.ok_or(TRAINING_ITEM_NOT_FOUND)?)?;
    if is_spent(&stored) && foreign_charge(core, &stored).await? {
        return Err(TRAINING_CHARGE_LOCKED);
    }
    let removed = sqlx::query("delete from training_item where id = $1 and person_id = $2")
        .bind(id)
        .bind(person)
        .execute(db)
        .await?;
    if removed.rows_affected() == 0 {
        return Err(TRAINING_ITEM_NOT_FOUND);
    }
    Ok(())
}

pub async fn read_budget(
    core: &CoreContract,
    db: &PgPool,
    team: Uuid,
    year: i32,
) -> Result<TeamBudgetResponse, CareerError> {
    owned(core, team).await?;
    let allocated: Option<i32> = sqlx::query_scalar(
        "select allocated_cents from team_budget where team_id = $1 and year = $2",
    )
    .bind(team)
    .bind(year)
    .fetch_optional(db)
    .await?;
    with_totals(core, db, team, year, allocated).await
}

/// Records neither a person nor the manager (a team row, kept through a handover), so it
/// holds no people lock.
pub async fn set_budget(
    core: &CoreContract,
    db: &PgPool,
    team: Uuid,
    year: i32,
    allocated_cents: i32,
) -> Result<TeamBudgetResponse, CareerError> {
    owned(core, team).await?;
    sqlx::query(
        "insert into team_budget (id, team_id, year, allocated_cents) values ($1, $2, $3, $4) \
         on conflict (team_id, year) do update set allocated_cents = excluded.allocated_cents, \
         updated_at = now()",
    )
    .bind(Uuid::new_v4())
    .bind(team)
    .bind(year)
    .bind(allocated_cents)
    .execute(db)
    .await?;
    with_totals(core, db, team, year, Some(allocated_cents)).await
}

async fn with_totals(
    core: &CoreContract,
    db: &PgPool,
    team: Uuid,
    year: i32,
    allocated_cents: Option<i32>,
) -> Result<TeamBudgetResponse, CareerError> {
    let (spent_cents, planned_cents): (i64, i64) = sqlx::query_as(
        "select \
         coalesce(sum(cost_cents) filter (where status in ('done', 'in_progress')), 0)::int8, \
         coalesce(sum(cost_cents) filter (where status = 'planned'), 0)::int8 \
         from training_item where budget_team_id = $1 and year = $2 and draft = false",
    )
    .bind(team)
    .bind(year)
    .fetch_one(db)
    .await?;
    Ok(TeamBudgetResponse {
        team_id: team,
        year,
        currency: core.currency().to_owned(),
        allocated_cents,
        spent_cents,
        planned_cents,
    })
}

/// The row values of a write, checked: the skill exists, and a cost is charged to a team pool
/// of this manager (the stored one may stay, so a new manager can edit an item charged before;
/// omitted with none stored, the person's team when they are in exactly one of the manager's).
/// The plan builder checks its items with it inside its transaction.
pub(crate) async fn item_values(
    core: &CoreContract,
    connection: &mut PgConnection,
    person: Uuid,
    body: &TrainingItemBody,
    stored_team: Option<Uuid>,
) -> Result<ItemValues, CareerError> {
    if let Some(competency) = body.competency_id {
        competency_exists(connection, competency).await?;
    }
    // No cost, no charge: an item without a cost counts in no team pool.
    let mut budget_team_id = None;
    if body.cost_cents.is_some() {
        budget_team_id = body.budget_team_id.unwrap_or(stored_team);
        if body.budget_team_id.is_none() && stored_team.is_none() {
            let teams = core.teams_of(PersonId(person)).await?;
            budget_team_id = match teams.as_slice() {
                [only] => Some(only.id.0),
                _ => None,
            };
        } else if let Some(team) = budget_team_id
            && budget_team_id != stored_team
        {
            owned(core, team).await?;
        }
        if budget_team_id.is_none() {
            return Err(BUDGET_TEAM_REQUIRED);
        }
    }
    Ok(ItemValues {
        year: body.year,
        title: body.title.clone(),
        kind: body.kind,
        competency_id: body.competency_id,
        when_text: body.when_text.clone(),
        cost_cents: body.cost_cents,
        budget_team_id,
        status: body.status,
        draft: body.draft,
    })
}

/// Whether the item is charged to a team pool this manager does not manage (after a handover).
async fn foreign_charge(
    core: &CoreContract,
    stored: &TrainingItemResponse,
) -> Result<bool, CareerError> {
    let Some(team) = stored.budget_team_id else {
        return Ok(false);
    };
    let teams = core.teams().await?;
    Ok(!teams.iter().any(|mine| mine.id.0 == team))
}

/// 404 team_not_found unless the team is the manager's own.
async fn owned(core: &CoreContract, team: Uuid) -> Result<(), CareerError> {
    let teams = core.teams().await?;
    if teams.iter().any(|mine| mine.id.0 == team) {
        Ok(())
    } else {
        Err(TEAM_NOT_FOUND)
    }
}
