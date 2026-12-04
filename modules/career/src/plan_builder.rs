//! The plan builder (`plan-builder.service.ts`, openwiki/modules/career.md, 2.6): the gap
//! analysis of a person the caller manages now, on a path towards a target level, and the save
//! that writes the placement and turns the picks into draft skills, draft training items and one
//! agenda item of the next 1:1, in one transaction. It reuses the growth, training and 1:1
//! checks and writes.

use bosco_contract::CoreContract;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::errors::{CareerError, PERSON_NOT_MANAGED, SKILL_NOT_PICKABLE};
use crate::growth::{levels_on_path, upsert_placement, upsert_skill};
use crate::growth_dto::{PlacementBody, SkillBody, SkillResponse};
use crate::hold::begin_for_person;
use crate::objectives::needs_managed;
use crate::one_on_ones::{PURPOSES, append_agenda_item, lock_active, managed_since, seal};
use crate::plan_builder_dto::{GapQuery, GapResponse, GapRowResponse, PlanBody, PlanResponse};
use crate::training::{insert_training_items, item_values};

/// The gap of one competency: expected at the target minus the lower of the self and manager
/// levels. None when a number is missing: a gap is shown only from recorded numbers.
fn gap_of(expected: Option<i16>, own: Option<i16>, manager: Option<i16>) -> Option<i16> {
    Some(expected? - own?.min(manager?))
}

/// One row per competency of the path: the person's assessment and the expectation at the
/// target.
async fn gap_rows(
    connection: &mut PgConnection,
    person: Uuid,
    query: &GapQuery,
) -> Result<Vec<GapRowResponse>, CareerError> {
    let rows = sqlx::query(
        "select c.id, c.name, a.self_level, a.manager_level, a.assessed_on::text as assessed_on, \
         e.expected_level from career_competency c \
         left join assessment a on a.competency_id = c.id and a.person_id = $1 \
         left join career_expectation e on e.competency_id = c.id and e.level_id = $2 \
         where c.path_id = $3 order by c.position, c.id",
    )
    .bind(person)
    .bind(query.target_level_id)
    .bind(query.path_id)
    .fetch_all(connection)
    .await?;
    let gap_row = |row: &sqlx::postgres::PgRow| -> Result<GapRowResponse, sqlx::Error> {
        let self_level: Option<i16> = row.try_get("self_level")?;
        let manager_level: Option<i16> = row.try_get("manager_level")?;
        let expected_level: Option<i16> = row.try_get("expected_level")?;
        Ok(GapRowResponse {
            competency_id: row.try_get("id")?,
            name: row.try_get("name")?,
            self_level,
            manager_level,
            assessed_on: row.try_get("assessed_on")?,
            expected_level,
            gap: gap_of(expected_level, self_level, manager_level),
            talk_it_through: self_level
                .zip(manager_level)
                .is_some_and(|(own, theirs)| own.abs_diff(theirs) >= 1),
        })
    };
    Ok(rows.iter().map(gap_row).collect::<Result<_, _>>()?)
}

/// The skills to write: each picked competency needs a positive gap. Sorted by competency, since
/// two saves upserting the same skills in another order would deadlock.
fn picked_skills(
    rows: &[GapRowResponse],
    competencies: &[Uuid],
) -> Result<Vec<(Uuid, SkillBody)>, CareerError> {
    let mut sorted = competencies.to_vec();
    sorted.sort_unstable();
    sorted
        .into_iter()
        .map(|competency| {
            let row = rows.iter().find(|row| row.competency_id == competency);
            match row.and_then(|row| row.expected_level.zip(row.gap)) {
                // now -> target: the lower of the two assessed levels, to the level expected.
                Some((expected, gap)) if gap > 0 => Ok((
                    competency,
                    SkillBody {
                        now_level: expected - gap,
                        target_level: expected,
                        draft: true,
                    },
                )),
                _ => Err(SKILL_NOT_PICKABLE),
            }
        })
        .collect()
}

/// 404 unless the caller manages the person now, the path exists and holds both levels.
async fn check(
    core: &CoreContract,
    connection: &mut PgConnection,
    person: Uuid,
    query: &GapQuery,
) -> Result<(), CareerError> {
    needs_managed(core, person).await?;
    let levels = [query.current_level_id, query.target_level_id];
    levels_on_path(connection, query.path_id, &levels).await
}

pub async fn gap(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    query: GapQuery,
) -> Result<GapResponse, CareerError> {
    let mut connection = db.acquire().await?;
    check(core, &mut connection, person, &query).await?;
    let rows = gap_rows(&mut connection, person, &query).await?;
    Ok(GapResponse {
        path_id: query.path_id,
        current_level_id: query.current_level_id,
        target_level_id: query.target_level_id,
        rows,
    })
}

/// The plan builder's agenda item, sealed before anything is written.
struct AgendaItem {
    one_on_one: Uuid,
    item: Uuid,
    sealed: Vec<u8>,
    /// The caller's current or next 1:1 exists; else the save creates it.
    exists: bool,
}

/// Seals the agenda item for the caller's current or next 1:1 with the person: the earliest
/// active one scheduled from the start of today (database time zone), else a new one, so a
/// caller without a key fails (no_manager_key) with nothing stored.
/// shortcut: two saves racing with no such 1:1 each create one, as in Nest.
async fn prepare_agenda_item(
    core: &CoreContract,
    connection: &mut PgConnection,
    person: Uuid,
    text: &str,
) -> Result<AgendaItem, CareerError> {
    let since = managed_since(core, person)
        .await?
        .ok_or(PERSON_NOT_MANAGED)?;
    let next: Option<Uuid> = sqlx::query_scalar(
        "select id from one_on_one where person_id = $1 and manager_id = $2 \
         and archived_at is null and created_at >= $3 \
         and scheduled_at >= date_trunc('day', now()) order by scheduled_at, id limit 1",
    )
    .bind(person)
    .bind(core.manager_id().0)
    .bind(since)
    .fetch_optional(connection)
    .await?;
    let one_on_one = next.unwrap_or_else(Uuid::new_v4);
    let item = Uuid::new_v4();
    let purpose = PURPOSES::agenda_item(one_on_one, item);
    let sealed = seal(core, person, text, &purpose).await?;
    Ok(AgendaItem {
        one_on_one,
        item,
        sealed,
        exists: next.is_some(),
    })
}

/// Adds the sealed item inside the save's transaction, which holds the person.
async fn write_agenda_item(
    core: &CoreContract,
    tx: &mut PgConnection,
    person: Uuid,
    agenda: &AgendaItem,
) -> Result<(), CareerError> {
    if agenda.exists {
        lock_active(core, &mut *tx, agenda.one_on_one).await?;
    } else {
        sqlx::query(
            "insert into one_on_one (id, person_id, manager_id, scheduled_at) \
             values ($1, $2, $3, now())",
        )
        .bind(agenda.one_on_one)
        .bind(person)
        .bind(core.manager_id().0)
        .execute(&mut *tx)
        .await?;
    }
    let (id, item) = (agenda.one_on_one, agenda.item);
    append_agenda_item(tx, id, item, &agenda.sealed, "plan_builder").await
}

/// Every check runs, and the agenda item is sealed, before the transaction: a missing key, an
/// item charged to a team that is not the caller's or a refused pick writes nothing. The gap is
/// read again inside the transaction, so the picks follow the assessments as they are when the
/// skills are written. The transaction holds the person ([`begin_for_person`]), so the save
/// cannot outlive their erasure. Not idempotent: a second save upserts the same skills, adds the
/// training items again and a second agenda item to the same 1:1 when it is the current or next
/// one.
pub async fn save(
    core: &CoreContract,
    db: &PgPool,
    person: Uuid,
    body: PlanBody,
) -> Result<PlanResponse, CareerError> {
    let query = body.gap_query();
    let mut connection = db.acquire().await?;
    check(core, &mut connection, person, &query).await?;
    let mut items = Vec::with_capacity(body.training_items.len());
    for item in &body.training_items {
        items.push(item_values(core, &mut connection, person, &item.0, None).await?);
    }
    // Refused before the agenda item is sealed, so a bad pick is not hidden by a missing key.
    picked_skills(
        &gap_rows(&mut connection, person, &query).await?,
        &body.competency_ids,
    )?;
    let agenda = prepare_agenda_item(core, &mut connection, person, &body.agenda_text).await?;
    drop(connection);
    let mut tx = begin_for_person(core, db, person).await?;
    let rows = gap_rows(&mut tx, person, &query).await?;
    let mut skills: Vec<SkillResponse> = Vec::with_capacity(body.competency_ids.len());
    for (competency, skill) in picked_skills(&rows, &body.competency_ids)? {
        skills.push(upsert_skill(&mut tx, person, competency, &skill).await?);
    }
    // Answered in the order picked, not in the order written.
    skills.sort_by_key(|skill| {
        body.competency_ids
            .iter()
            .position(|id| *id == skill.competency_id)
    });
    let placement = PlacementBody {
        path_id: body.path_id,
        current_level_id: body.current_level_id,
        target_level_id: Some(body.target_level_id),
        target_date: body.target_date,
    };
    upsert_placement(&mut tx, person, &placement).await?;
    let training_items = insert_training_items(&mut tx, person, &items).await?;
    write_agenda_item(core, &mut tx, person, &agenda).await?;
    tx.commit().await?;
    Ok(PlanResponse {
        skills,
        training_items,
        one_on_one_id: agenda.one_on_one,
        agenda_item_id: agenda.item,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(competency: Uuid, expected: Option<i16>, own: Option<i16>) -> GapRowResponse {
        GapRowResponse {
            competency_id: competency,
            name: String::new(),
            self_level: own,
            manager_level: own,
            assessed_on: None,
            expected_level: expected,
            gap: gap_of(expected, own, own),
            talk_it_through: false,
        }
    }

    #[test]
    fn the_gap_needs_every_number() {
        assert_eq!(
            gap_of(Some(4), Some(2), Some(3)),
            Some(2),
            "lower level counts"
        );
        assert_eq!(gap_of(None, Some(2), Some(3)), None, "no expectation");
        assert_eq!(gap_of(Some(4), None, Some(3)), None, "not assessed");
    }

    #[test]
    fn picks_need_a_positive_gap_and_come_sorted() {
        let (low, high) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let rows = [row(low, Some(4), Some(2)), row(high, Some(3), Some(1))];
        let picks = picked_skills(&rows, &[high, low]).unwrap();
        let ids: Vec<Uuid> = picks.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [low, high], "sorted by competency");
        assert_eq!(
            (
                picks[0].1.now_level,
                picks[0].1.target_level,
                picks[0].1.draft
            ),
            (2, 4, true),
            "now -> target, draft"
        );
        let flat = [row(low, Some(2), Some(2))];
        assert!(picked_skills(&flat, &[low]).is_err(), "no gap");
        assert!(
            picked_skills(&rows, &[Uuid::from_u128(3)]).is_err(),
            "not on the path"
        );
    }
}
