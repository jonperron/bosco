//! The mail jobs: `send` (the link, once per recipient, when the survey opens) and `remind` (a
//! fresh link to every recipient, once per reminder). Only the token's hash is stored, so every
//! mail carries a new token and the previous link stops working: the newest mail always works.
//! A recipient who answered gets the same reminder, but its token is never stored: the link
//! 404s like their used one, and the mail (and its audit row) says nothing of the answer.
//! A job is retried, so it is idempotent: the recipient row is marked in the transaction that
//! commits after the mail left; a retry finds it marked and sends nothing.

use bosco_contract::{CoreContract, ModuleDatabase, ModuleError, PersonId, PublicToken};
use serde_json::{Map, Value, json};
use sqlx::Row;
use uuid::Uuid;

use crate::model::Language;
use crate::store::taking_answers;

pub const SEND: &str = "send";
pub const REMIND: &str = "remind";

/// The job data: ids only. `personId` lets the core's erasure of that person drop the job.
pub fn data(survey: Uuid, recipient: Uuid, person: Uuid) -> Map<String, Value> {
    let value = json!({
        "surveyId": survey.to_string(),
        "recipientId": recipient.to_string(),
        "personId": person.to_string(),
    });
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

fn id_in(data: &Map<String, Value>, key: &str) -> Result<Uuid, ModuleError> {
    data.get(key)
        .and_then(Value::as_str)
        .and_then(|text| Uuid::parse_str(text).ok())
        .ok_or_else(|| ModuleError::Other(format!("job data has no {key}")))
}

/// Runs `send` or `remind` for the recipient `data` names, as the manager who queued it.
pub async fn run(
    name: &str,
    data: &Map<String, Value>,
    core: &CoreContract,
    db: &ModuleDatabase,
) -> Result<(), ModuleError> {
    let reminder = match name {
        SEND => false,
        REMIND => true,
        _ => return Err(ModuleError::NoHandler),
    };
    let recipient = id_in(data, "recipientId")?;
    let mut tx = db.pool().begin().await?;
    // Bounded: a held lock fails the run, which is retried later.
    for bound in [
        "set local lock_timeout = '5s'",
        "set local statement_timeout = '10s'",
    ] {
        sqlx::query(bound).execute(&mut *tx).await?;
    }
    // The survey row first, share-locked, as every route locks it before its recipients (no
    // deadlock with a close): a job queued inside an open or remind transaction waits for its
    // commit and then sees the survey open (or the reminder recorded).
    sqlx::query(
        "select 1 from survey s join recipient r on r.survey_id = s.id where r.id = $1 \
         for share of s",
    )
    .bind(recipient)
    .fetch_optional(&mut *tx)
    .await?;
    let found = sqlx::query(concat!(
        "select r.person_id, s.title, s.language, s.closes_on::text as closes_on, \
         (r.answered_at is not null) as answered, (",
        taking_answers!(),
        ") as asking, \
         (r.sent_at is null) as unsent, \
         (s.reminded_at is not null and (r.last_reminded_at is null \
           or r.last_reminded_at < s.reminded_at)) as unreminded \
         from recipient r join survey s on s.id = r.survey_id \
         where r.id = $1 and s.author_manager_id = $2 \
         for update of r"
    ))
    .bind(recipient)
    .bind(core.manager_id().0)
    .fetch_optional(&mut *tx)
    .await?;
    // Gone (deleted survey, erased person) or another manager's: nothing to send.
    let Some(row) = found else {
        return Ok(());
    };
    let unsent: bool = row.try_get("unsent")?;
    let answered: bool = row.try_get("answered")?;
    let due = if reminder {
        row.try_get::<bool, _>("unreminded")?
    } else {
        unsent && !answered
    };
    if !(row.try_get::<bool, _>("asking")? && due) {
        return Ok(());
    }
    let language: String = row.try_get("language")?;
    let language = Language::parse(&language).unwrap_or(Language::En);
    let title: String = row.try_get("title")?;
    let closes_on: Option<String> = row.try_get("closes_on")?;
    let token = PublicToken::generate().map_err(|error| ModuleError::Other(error.to_string()))?;
    // An answered recipient keeps no token: the mailed one is never stored, so it 404s.
    sqlx::query(
        "update recipient set token_hash = case when $4 then token_hash else $2 end, \
         sent_at = coalesce(sent_at, now()), \
         last_reminded_at = case when $3 then now() else last_reminded_at end where id = $1",
    )
    .bind(recipient)
    .bind(token.hash.as_bytes().as_slice())
    .bind(reminder)
    .bind(answered)
    .execute(&mut *tx)
    .await?;
    let link = format!("{}/s#{}", core.public_url(), token.link);
    // A reminder that overtakes a pending first mail is that first mail, worded as such.
    let mail = Mail::new(
        language,
        reminder && !unsent,
        &title,
        &link,
        closes_on.as_deref(),
    );
    let person = PersonId(row.try_get("person_id")?);
    // Not managed any more (handed over, erased): nothing left; the stored link stays as it was.
    if core.send_mail(person, &mail.subject, &mail.body).await? {
        tx.commit().await?;
    }
    Ok(())
}

/// A survey mail, in the survey's language.
pub struct Mail {
    pub subject: String,
    pub body: String,
}

impl Mail {
    pub fn new(
        language: Language,
        reminder: bool,
        title: &str,
        link: &str,
        closes_on: Option<&str>,
    ) -> Self {
        let (prefix, intro, privacy, action, closing, answered) = match language {
            Language::En => (
                if reminder { "Reminder: " } else { "Survey: " },
                "Your manager asks for your answers to the survey",
                "Your answers are anonymous: your manager sees aggregate results (and the free-text \
                 answers, with no name), only once the survey is closed and at least 5 people \
                 have answered.",
                "Answer here (this link is yours alone, do not share it; it works once, and only \
                 the newest link Bosco sent you works):",
                "Answers are taken until",
                "If you already answered, ignore this mail: your answer is kept, and this link \
                 will not take a second one.",
            ),
            Language::Fr => (
                if reminder {
                    "Rappel : "
                } else {
                    "Questionnaire : "
                },
                "Votre manager vous demande de répondre au questionnaire",
                "Vos réponses sont anonymes : votre manager voit des résultats agrégés (et les \
                 réponses libres, sans nom), seulement après la clôture du questionnaire, si 5 \
                 personnes au moins ont répondu.",
                "Répondez ici (ce lien est personnel, ne le partagez pas ; il sert une fois, et \
                 seul le dernier lien envoyé par Bosco fonctionne) :",
                "Réponses acceptées jusqu'au",
                "Si vous avez déjà répondu, ignorez ce message : votre réponse est conservée, et \
                 ce lien n'en acceptera pas une deuxième.",
            ),
        };
        // The contract takes at most 200 characters of subject.
        let subject: String = format!("{prefix}{title}").chars().take(200).collect();
        let quoted = match language {
            Language::En => format!("\"{title}\""),
            Language::Fr => format!("« {title} »"),
        };
        let mut body = format!("{intro} {quoted}.\n\n{privacy}\n\n{action}\n{link}\n");
        if reminder {
            body.push_str(&format!("\n{answered}\n"));
        }
        if let Some(day) = closes_on {
            body.push_str(&format!("\n{closing} {day}.\n"));
        }
        Self { subject, body }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mail_carries_the_link_in_the_survey_language_and_a_short_subject() {
        let link = "https://bosco.example.test/s#token";
        let english = Mail::new(Language::En, false, "Q4 health", link, Some("2026-12-31"));
        assert_eq!(english.subject, "Survey: Q4 health", "subject");
        assert!(english.body.contains(link), "link in the body");
        assert!(english.body.contains("2026-12-31"), "closing day");
        let french = Mail::new(Language::Fr, true, &"t".repeat(200), link, None);
        assert!(french.subject.starts_with("Rappel : "), "french reminder");
        assert_eq!(french.subject.chars().count(), 200, "subject capped");
        assert!(french.body.contains("anonymes"), "french body");
        assert!(
            french.body.contains("déjà répondu"),
            "french: answered may ignore it"
        );
        assert!(
            french
                .body
                .contains("après la clôture du questionnaire, si 5 personnes"),
            "french: the 5-answer threshold"
        );
        let reminder = Mail::new(Language::En, true, "Q4 health", link, None);
        assert!(
            reminder
                .body
                .contains("If you already answered, ignore this mail"),
            "english: answered may ignore it"
        );
        assert!(
            english
                .body
                .contains("once the survey is closed and at least 5 people"),
            "the 5-answer threshold"
        );
        assert!(
            !english.body.contains("already answered"),
            "a first mail does not say it"
        );
    }

    #[test]
    fn job_data_names_ids_only() {
        let (survey, recipient, person) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let data = data(survey, recipient, person);
        assert_eq!(id_in(&data, "recipientId").unwrap(), recipient, "recipient");
        assert_eq!(
            data["personId"],
            person.to_string(),
            "person, for the erasure"
        );
        assert!(id_in(&Map::new(), "recipientId").is_err(), "missing id");
    }
}
