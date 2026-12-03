//! The ids a request names, and the proofs that the rights were checked. Ids are plain values
//! anyone builds (from a path or a body); proofs have private fields, no `Deserialize` and no
//! public constructor, so only [`RightsService`](crate::RightsService) hands them out.

use uuid::Uuid;

/// A `core.person` id, as a request names it. Naming a person proves nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PersonId(pub Uuid);

/// A `core.team` id, as a request names it. Naming a team proves nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TeamId(pub Uuid);

/// The signed-in manager: an account linked to a person, who they are in the attachments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerContext {
    person_id: PersonId,
}

impl ManagerContext {
    pub(crate) fn new(person_id: PersonId) -> Self {
        Self { person_id }
    }

    /// The manager's `core.person` id.
    pub fn person_id(&self) -> PersonId {
        self.person_id
    }
}

/// Proof that the manager currently manages the person: their open attachment names the
/// manager. Not `Clone`: a proof answers for the check it came from, not for later requests.
#[derive(Debug, PartialEq, Eq)]
pub struct Managed<T> {
    manager: PersonId,
    subject: T,
}

impl<T: Copy> Managed<T> {
    pub(crate) fn new(manager: PersonId, subject: T) -> Self {
        Self { manager, subject }
    }

    /// The manager the check was made for.
    pub fn manager(&self) -> PersonId {
        self.manager
    }

    /// The managed person.
    pub fn subject(&self) -> T {
        self.subject
    }
}

/// Proof that the team belongs to the manager (`team.manager_person_id`). Not `Clone`, as
/// [`Managed`].
#[derive(Debug, PartialEq, Eq)]
pub struct ManagerOf<T> {
    manager: PersonId,
    subject: T,
}

impl<T: Copy> ManagerOf<T> {
    pub(crate) fn new(manager: PersonId, subject: T) -> Self {
        Self { manager, subject }
    }

    /// The owner the check was made for.
    pub fn manager(&self) -> PersonId {
        self.manager
    }

    /// The owned team.
    pub fn subject(&self) -> T {
        self.subject
    }
}

/// Proof that the manager may read the archived 1:1 notes `author` wrote about `person`
/// (see [`RightsService::archived_one_on_one`](crate::RightsService::archived_one_on_one)).
/// It covers that pair, not one note: the read must filter on [`author`](Self::author) and
/// [`person`](Self::person), never on ids from the request.
#[derive(Debug, PartialEq, Eq)]
pub struct ArchivedOneOnOneRead {
    reader: PersonId,
    author: PersonId,
    person: PersonId,
}

impl ArchivedOneOnOneRead {
    pub(crate) fn new(reader: PersonId, author: PersonId, person: PersonId) -> Self {
        Self {
            reader,
            author,
            person,
        }
    }

    /// The manager allowed to read.
    pub fn reader(&self) -> PersonId {
        self.reader
    }

    /// The manager who wrote the notes.
    pub fn author(&self) -> PersonId {
        self.author
    }

    /// The person the notes are about.
    pub fn person(&self) -> PersonId {
        self.person
    }
}
