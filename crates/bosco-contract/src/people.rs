//! The people of the signed-in manager (port of `apps/api/src/people/people.service.ts`):
//! only those whose current attachment names them. Every operation on one person takes the
//! [`Managed`] proof; listing, creating and importing take the [`ManagerContext`].

use bosco_db::DriverError;
use bosco_db::access::{self, AccessError, HandoverRefusal, PersonChanges};
use bosco_db::managed_people_import::{
    self, ManagedImportError, ManagedImportResult, ManagedPersonInput,
};
use bosco_db::people_lock::PeopleLockError;
use sqlx::{PgPool, Postgres, Transaction};

pub use bosco_db::access::{Person, PersonHandedOver};

use crate::people_csv::{
    PEOPLE_CSV_MAX_BYTES, PeopleCsvProblem, PeopleCsvProblemCode, PeopleCsvRow, read_people_csv,
};
use crate::proofs::{Managed, ManagerContext, PersonId};
use crate::validation::{Email, Name};

/// Seconds a client waits before retrying a busy people write: the lock wait bound of
/// `bosco-db` (Nest's `PEOPLE_WRITES_RETRY_AFTER_SECONDS`).
pub const PEOPLE_WRITES_RETRY_AFTER_SECONDS: u32 = 5;

/// Why a people operation was refused. Each variant is one Nest answer (status, code,
/// message); the table is in `openwiki/architecture/rust-contract-people.md`.
#[derive(Debug, thiserror::Error)]
pub enum PeopleError {
    /// 404: the manager does not manage this person (now); whether it exists is not said.
    #[error("No such person among the people you manage.")]
    NotManaged,
    /// 409: another person already has this email (case-insensitive).
    #[error("This email already belongs to another person.")]
    EmailTaken,
    /// 409: the person signs in; their email follows their account.
    #[error("This person signs in with an account; their email cannot be changed here.")]
    LinkedPersonEmail,
    /// 422, code `new_manager_not_eligible`: no signed-in manager has this email, or it is the
    /// caller's or the person's. One answer for every case.
    #[error("No manager who can take over has this email.")]
    NewManagerNotEligible,
    /// 409: the new manager reports to the person, directly or not.
    #[error("The new manager reports to this person, directly or not.")]
    ManagerCycle,
    /// 413, code `payload_too_large`: the file is over [`PEOPLE_CSV_MAX_BYTES`].
    #[error("the people CSV is too large")]
    CsvTooLarge,
    /// 422, code `people_csv_invalid`: nothing imported; at most 100 problems.
    #[error("invalid people CSV, nothing imported")]
    CsvInvalid { problems: Vec<PeopleCsvProblem> },
    /// 503, code `people_writes_busy`, `Retry-After`: another people write held the lock.
    #[error("Another people write is in progress; try again shortly.")]
    Busy,
    /// 503, code `people_import_timeout`, `Retry-After`: an import statement timed out.
    #[error("The people import took too long; try again shortly.")]
    ImportTimeout,
    /// 500: the database failed.
    #[error("database query failed: {0}")]
    Database(#[source] DriverError),
}

impl From<AccessError> for PeopleError {
    fn from(error: AccessError) -> Self {
        match error {
            AccessError::ManagerCycle => Self::ManagerCycle,
            AccessError::PersonEmailConflict => Self::EmailTaken,
            AccessError::LinkedPersonEmail => Self::LinkedPersonEmail,
            // A concurrent handover ended the attachment since the proof was made.
            AccessError::HandoverRefused(HandoverRefusal::NotCurrentManager) => Self::NotManaged,
            AccessError::HandoverRefused(HandoverRefusal::NewManagerNotEligible) => {
                Self::NewManagerNotEligible
            }
            AccessError::PeopleLock(error) => error.into(),
            AccessError::Query(error) => Self::Database(error),
        }
    }
}

impl From<PeopleLockError> for PeopleError {
    fn from(error: PeopleLockError) -> Self {
        match error {
            PeopleLockError::Busy => Self::Busy,
            PeopleLockError::Query(error) => Self::Database(error),
        }
    }
}

/// The people operations of the people routes.
#[derive(Debug, Clone)]
pub struct PeopleService {
    pool: PgPool,
}

impl PeopleService {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The people the manager manages now, by name.
    pub async fn list(&self, manager: &ManagerContext) -> Result<Vec<Person>, PeopleError> {
        Ok(access::list_managed_persons(&self.pool, manager.person_id().0).await?)
    }

    /// The person, if the manager still manages them.
    pub async fn read(&self, person: &Managed<PersonId>) -> Result<Person, PeopleError> {
        access::find_managed_person(&self.pool, person.manager().0, person.subject().0)
            .await?
            .ok_or(PeopleError::NotManaged)
    }

    /// A new person, managed by the manager.
    pub async fn create(
        &self,
        manager: &ManagerContext,
        display_name: &Name,
        email: &Email,
    ) -> Result<Person, PeopleError> {
        Ok(access::create_managed_person(
            &self.pool,
            manager.person_id().0,
            display_name.as_str(),
            email.as_str(),
        )
        .await?)
    }

    /// Changes the fields given; `None` leaves a field as it is.
    pub async fn update(
        &self,
        person: &Managed<PersonId>,
        display_name: Option<&Name>,
        email: Option<&Email>,
    ) -> Result<Person, PeopleError> {
        let changes = PersonChanges {
            display_name: display_name.map(|name| name.as_str().to_owned()),
            email: email.map(|email| email.as_str().to_owned()),
        };
        access::update_managed_person(&self.pool, person.manager().0, person.subject().0, &changes)
            .await?
            .ok_or(PeopleError::NotManaged)
    }

    /// Creates the new people of the file under the manager and renames the ones they manage.
    /// A row naming anyone else refuses the whole file with `not_managed` on its line, which
    /// does not say who manages them. Only the first such line is reported: one existence
    /// probe per request, as the create route.
    pub async fn import_csv(
        &self,
        manager: &ManagerContext,
        csv: &str,
    ) -> Result<ManagedImportResult, PeopleError> {
        if csv.len() > PEOPLE_CSV_MAX_BYTES {
            return Err(PeopleError::CsvTooLarge);
        }
        let rows = read_people_csv(csv).map_err(|problems| PeopleError::CsvInvalid { problems })?;
        let inputs: Vec<ManagedPersonInput> = rows
            .iter()
            .map(|row| ManagedPersonInput {
                display_name: row.display_name.as_str().to_owned(),
                email: row.email.as_str().to_owned(),
            })
            .collect();
        let imported = managed_people_import::import_managed_people(
            &self.pool,
            manager.person_id().0,
            &inputs,
        )
        .await;
        imported.map_err(|error| import_error(error, &rows))
    }

    /// Hands the person over to the manager whose account has this email, inside `tx`: the
    /// caller publishes the `person.handed-over` event in the same transaction, then commits,
    /// so a rolled back handover publishes nothing.
    pub async fn hand_over(
        tx: &mut Transaction<'_, Postgres>,
        person: &Managed<PersonId>,
        to_manager_email: &Email,
    ) -> Result<PersonHandedOver, PeopleError> {
        let handover = access::Handover {
            person_id: person.subject().0,
            from_manager_id: person.manager().0,
            to_manager_email: to_manager_email.as_str().to_owned(),
        };
        Ok(access::hand_over_person(tx, &handover).await?)
    }
}

/// An import refusal as the routes answer it: a foreign row is reported on its line.
fn import_error(error: ManagedImportError, rows: &[PeopleCsvRow]) -> PeopleError {
    match error {
        ManagedImportError::NotManaged { indexes } => {
            let line = indexes
                .first()
                .and_then(|&index| rows.get(index))
                .map_or(0, |row| row.line);
            PeopleError::CsvInvalid {
                problems: vec![PeopleCsvProblem {
                    line,
                    code: PeopleCsvProblemCode::NotManaged,
                }],
            }
        }
        ManagedImportError::Timeout => PeopleError::ImportTimeout,
        ManagedImportError::PeopleLock(error) => error.into(),
        ManagedImportError::Query(error) => PeopleError::Database(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_an_import_statement_timeout_to_its_own_busy_answer() {
        let mapped = import_error(ManagedImportError::Timeout, &[]);
        assert!(matches!(mapped, PeopleError::ImportTimeout), "{mapped:?}");
        let mapped = import_error(ManagedImportError::PeopleLock(PeopleLockError::Busy), &[]);
        assert!(matches!(mapped, PeopleError::Busy), "{mapped:?}");
    }

    #[test]
    fn reports_a_foreign_row_on_its_line_or_line_0_without_one() {
        let rows =
            crate::people_csv::read_people_csv("display_name,email\nA,a@example.test\n").unwrap();
        let line = |indexes: Vec<usize>| match import_error(
            ManagedImportError::NotManaged { indexes },
            &rows,
        ) {
            PeopleError::CsvInvalid { problems } => problems,
            other => panic!("{other:?}"),
        };
        let not_managed = |line| PeopleCsvProblem {
            line,
            code: PeopleCsvProblemCode::NotManaged,
        };
        assert_eq!(line(vec![0]), [not_managed(2)], "first row is line 2");
        assert_eq!(line(vec![]), [not_managed(0)], "no index");
    }
}
