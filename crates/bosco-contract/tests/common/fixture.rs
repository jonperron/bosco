//! The rights matrix fixture: the actors, their sign-in and the target handed over from
//! previous to current, shared by the matrix tests.

use bosco_contract::{ManagerContext, PersonId, RightsError, RightsService};
use bosco_db::access::{self, Handover};
use bosco_db::accounts::{self, OidcIdentity};
use bosco_db::sessions;
use sqlx::PgPool;
use uuid::Uuid;

/// Who acts, seen from the target person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Current,
    Previous,
    Other,
    NPlus2,
    Unlinked,
}

impl Actor {
    pub fn name(self) -> &'static str {
        match self {
            Actor::Current => "current",
            Actor::Previous => "previous",
            Actor::Other => "other",
            Actor::NPlus2 => "nPlus2",
            Actor::Unlinked => "unlinked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    NotFound,
    Unlinked,
    NoSession,
}

pub fn decide<T>(result: Result<T, RightsError>) -> Decision {
    match result {
        Ok(_) => Decision::Allowed,
        Err(RightsError::NotFound) => Decision::NotFound,
        Err(RightsError::Unlinked) => Decision::Unlinked,
        Err(RightsError::NoSession) => Decision::NoSession,
        Err(error) => panic!("unexpected rights error: {error}"),
    }
}

/// An actor's session token and person (`None` for the unlinked account).
pub struct SignedIn {
    pub account: Uuid,
    pub token: String,
    pub person: Option<Uuid>,
}

/// previous hands the target over to current; nPlus2 manages current; other manages no one;
/// unlinked is an account with no person. Fictitious records on example.test (RFC 2606).
pub struct Fixture {
    pub target: PersonId,
    pub current: SignedIn,
    pub previous: SignedIn,
    pub other: SignedIn,
    pub n_plus_2: SignedIn,
    pub unlinked: SignedIn,
}

impl Fixture {
    pub fn signed_in(&self, actor: Actor) -> &SignedIn {
        match actor {
            Actor::Current => &self.current,
            Actor::Previous => &self.previous,
            Actor::Other => &self.other,
            Actor::NPlus2 => &self.n_plus_2,
            Actor::Unlinked => &self.unlinked,
        }
    }

    pub fn person(&self, actor: Actor) -> PersonId {
        PersonId(self.signed_in(actor).person.unwrap())
    }

    pub async fn manager(
        &self,
        rights: &RightsService,
        actor: Actor,
    ) -> Result<ManagerContext, RightsError> {
        rights
            .manager_for_session(&self.signed_in(actor).token)
            .await
    }
}

/// Signs `name` in: the account (linked to a person at sign-in) and a session.
pub async fn sign_in(pool: &PgPool, name: &str) -> (Uuid, SignedIn) {
    let identity = OidcIdentity {
        subject: format!("sub-{name}"),
        email: format!("{name}@example.test"),
        display_name: name.to_owned(),
    };
    let account = accounts::upsert_account_from_oidc(pool, &identity)
        .await
        .unwrap();
    let session = sessions::create_session(pool, account.id, 3600)
        .await
        .unwrap();
    let signed_in = SignedIn {
        account: account.id,
        token: session.token,
        person: account.person_id,
    };
    (account.id, signed_in)
}

pub async fn build_fixture(pool: &PgPool) -> Fixture {
    let (_, previous) = sign_in(pool, "previous").await;
    let (_, current) = sign_in(pool, "current").await;
    let (_, other) = sign_in(pool, "other").await;
    let (_, n_plus_2) = sign_in(pool, "nplus2").await;
    sqlx::query("insert into core.manager_attachment (person_id, manager_id) values ($1, $2)")
        .bind(current.person.unwrap())
        .bind(n_plus_2.person.unwrap())
        .execute(pool)
        .await
        .unwrap();
    let target = access::create_managed_person(
        pool,
        previous.person.unwrap(),
        "Target",
        "target@example.test",
    )
    .await
    .unwrap();
    hand_over(
        pool,
        target.id,
        previous.person.unwrap(),
        "current@example.test",
    )
    .await;
    // An account created before the link existed: no person.
    let (unlinked_id, unlinked) = sign_in(pool, "unlinked").await;
    sqlx::query("update core.account set person_id = null where id = $1")
        .bind(unlinked_id)
        .execute(pool)
        .await
        .unwrap();
    Fixture {
        target: PersonId(target.id),
        current,
        previous,
        other,
        n_plus_2,
        unlinked: SignedIn {
            person: None,
            ..unlinked
        },
    }
}

pub async fn hand_over(pool: &PgPool, person: Uuid, from: Uuid, to_email: &str) {
    let mut tx = pool.begin().await.unwrap();
    access::hand_over_person(
        &mut tx,
        &Handover {
            person_id: person,
            from_manager_id: from,
            to_manager_email: to_email.to_owned(),
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// Asserts every row and names each failing one.
pub fn assert_rows(table: &str, failures: Vec<String>) {
    assert!(
        failures.is_empty(),
        "{table}: {} row(s) flipped:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
