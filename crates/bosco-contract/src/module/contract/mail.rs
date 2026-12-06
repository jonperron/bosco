//! The contract's person email (`people:email`) and outbound mail (`mail`): only people the
//! manager manages now, at the address core holds; a module never passes an address.

use bosco_db::access;
pub use bosco_db::audit_log::MAIL_LIMIT_PER_HOUR;
use bosco_db::audit_log::{MailSlot, append_mail_entry};

use super::{ContractError, CoreContract, is_blank};
use crate::PersonId;
use crate::mail::SendFailure;
use crate::module::ModuleRight;

/// Longest mail subject, in characters.
pub const MAX_MAIL_SUBJECT_LENGTH: usize = 200;

/// Largest mail body, in UTF-8 bytes.
pub const MAX_MAIL_BODY_BYTES: usize = 64 * 1024;

impl CoreContract {
    /// The email of the person if the manager manages them now, else `None` (whether or not
    /// they exist). Needs `people:email`.
    pub async fn find_person_email(
        &self,
        person: PersonId,
    ) -> Result<Option<String>, ContractError> {
        self.needs(ModuleRight::PeopleEmail)?;
        let pool = &self.services.pool;
        let found = access::find_managed_person(pool, self.manager_id().0, person.0).await?;
        Ok(found.map(|found| found.email))
    }

    /// Mails `person` a plain-text message at the address core holds, if the manager manages
    /// them now: `Ok(true)` once the server took it, `Ok(false)` (nothing sent) otherwise.
    /// Each attempt is audited first (manager, person, module; no body), so a mail never
    /// leaves without a trace. Call it from a job (retried), one mail per job (queue one job
    /// per recipient), and mark the mail sent in the same transaction as the job's success: a
    /// job is rerun from the start, so a second mail in it would send the first one again.
    /// The attachment is checked outside the people-writes lock (an SMTP exchange is too long
    /// to hold it): a handover landing during the call can still let this one, audited, mail
    /// out. At most [`MAIL_LIMIT_PER_HOUR`] attempts per manager in any hour, all modules and
    /// instances together: past it, [`ContractError::MailRateLimited`], nothing audited or
    /// sent; return it from the job (`?`) and the runner runs the job again once a slot frees,
    /// without spending an attempt. Needs `mail`.
    pub async fn send_mail(
        &self,
        person: PersonId,
        subject: &str,
        text_body: &str,
    ) -> Result<bool, ContractError> {
        self.needs(ModuleRight::Mail)?;
        // One header line: a control character could inject headers.
        if is_blank(subject)
            || subject.chars().any(char::is_control)
            || subject.chars().count() > MAX_MAIL_SUBJECT_LENGTH
            || text_body.len() > MAX_MAIL_BODY_BYTES
        {
            return Err(ContractError::MailInvalid);
        }
        let mailer = self
            .services
            .mailer
            .as_ref()
            .ok_or(ContractError::MailNotConfigured)?;
        let pool = &self.services.pool;
        let manager = self.manager_id().0;
        let Some(found) = access::find_managed_person(pool, manager, person.0).await? else {
            return Ok(false);
        };
        match append_mail_entry(pool, manager, person.0, self.module.name).await {
            Ok(MailSlot::Taken) => {}
            Ok(MailSlot::Full {
                retry_after_seconds,
            }) => {
                return Err(ContractError::MailRateLimited {
                    retry_after_seconds,
                });
            }
            Err(error) => {
                let code = error.code().unwrap_or_else(|| "unknown".to_owned());
                tracing::error!("Audit write failed: {code}");
                return Err(ContractError::AuditUnavailable);
            }
        }
        mailer
            .send(&found.email, subject, text_body)
            .await
            .map_err(|failure| match failure {
                SendFailure::Rejected => ContractError::MailRejected,
                SendFailure::Failed => ContractError::MailFailed,
            })?;
        Ok(true)
    }
}
