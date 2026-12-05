//! The core's outbound mail over SMTP (`SMTP_URL`, `SMTP_FROM`): modules reach it only through
//! [`crate::CoreContract::send_mail`], which picks the address; nothing here takes one from a
//! module.

use std::time::Duration;

use lettre::message::header::ContentType;
use lettre::message::{Mailbox, Message};
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use url::{Host, Url};

/// Why `SMTP_URL` or `SMTP_FROM` was refused. The messages never repeat the URL: it carries
/// the SMTP password.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MailConfigError {
    #[error("SMTP_URL must be an smtps:// or smtp:// URL with a host")]
    Url,
    #[error(
        "SMTP_URL must use TLS: smtps://, or smtp:// with ?tls=required (plain smtp:// only to \
         a loopback host)"
    )]
    Plaintext,
    /// The TLS settings could not be prepared (the URL itself passed the checks above).
    #[error("SMTP_URL: the TLS client could not be set up")]
    Tls,
    #[error("SMTP_FROM must be a mail address, such as \"Bosco <bosco@example.com>\"")]
    From,
}

/// Why a mail did not go out. Carries no server text: an SMTP reply can repeat the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendFailure {
    /// The server refused it for good (5xx): retrying sends nothing more.
    Rejected,
    /// Anything else (connection, TLS, timeout, 4xx): a retry may succeed.
    Failed,
}

/// Longest whole SMTP exchange of one mail (lettre's own limit is per command), well inside
/// a job's lease.
const SEND_TIMEOUT: Duration = Duration::from_secs(60);

/// The SMTP transport and sender address, built once at startup. Each send opens a fresh
/// connection, bounded by [`SEND_TIMEOUT`].
#[derive(Clone)]
pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl std::fmt::Debug for Mailer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither the transport (credentials) nor the sender (may be a personal address).
        f.debug_struct("Mailer").finish_non_exhaustive()
    }
}

fn is_loopback(host: Option<Host<&str>>) -> bool {
    match host {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        // smtp is not a special scheme: the url crate leaves an IPv4 literal as a domain.
        Some(Host::Domain(name)) => {
            name.eq_ignore_ascii_case("localhost")
                || name
                    .parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|ip| ip.is_loopback())
        }
        None => false,
    }
}

impl Mailer {
    /// Checks the settings without connecting: `smtps://user:pass@host:465`, or
    /// `smtp://...?tls=required` (STARTTLS); a plaintext `smtp://` only to a loopback relay,
    /// so credentials and mail never cross a network in clear.
    pub fn new(url: &str, from: &str) -> Result<Self, MailConfigError> {
        let parsed = Url::parse(url).map_err(|_| MailConfigError::Url)?;
        let mut tls_values = parsed.query_pairs().filter(|(key, _)| key == "tls");
        let tls = tls_values.next().map(|(_, value)| value.into_owned());
        // lettre reads the first one too; a second is refused rather than left ambiguous.
        if tls_values.next().is_some() {
            return Err(MailConfigError::Plaintext);
        }
        match parsed.scheme() {
            "smtps" => {}
            "smtp" if tls.as_deref() == Some("required") || is_loopback(parsed.host()) => {}
            "smtp" => return Err(MailConfigError::Plaintext),
            _ => return Err(MailConfigError::Url),
        }
        if parsed.host_str().is_none_or(str::is_empty) {
            return Err(MailConfigError::Url);
        }
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
            .map_err(|_| MailConfigError::Tls)?
            .build();
        let from = from.parse().map_err(|_| MailConfigError::From)?;
        Ok(Self { transport, from })
    }

    /// Sends one plain-text mail. Crate-only: the contract checks the right and the attachment
    /// and takes `to` from core.
    pub(crate) async fn send(
        &self,
        to: &str,
        subject: &str,
        text_body: &str,
    ) -> Result<(), SendFailure> {
        let to: Address = to.parse().map_err(|_| {
            tracing::warn!("Mail not sent: the stored address does not parse");
            SendFailure::Failed
        })?;
        let message = Message::builder()
            .from(self.from.clone())
            .to(Mailbox::new(None, to))
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(text_body.to_owned())
            .map_err(|_| {
                tracing::warn!("Mail not sent: the message could not be built");
                SendFailure::Failed
            })?;
        let sent = tokio::time::timeout(SEND_TIMEOUT, self.transport.send(message)).await;
        let Ok(sent) = sent else {
            tracing::warn!("Mail not sent: the SMTP exchange took over {SEND_TIMEOUT:?}");
            return Err(SendFailure::Failed);
        };
        sent.map(drop).map_err(|error| {
            // The reply code only: the reply text and the error can name the recipient.
            let code = error
                .status()
                .map_or_else(|| "none".to_owned(), |code| code.to_string());
            tracing::warn!(
                "Mail not sent: SMTP code {code}, permanent {}, timeout {}, tls {}",
                error.is_permanent(),
                error.is_timeout(),
                error.is_tls()
            );
            if error.is_permanent() {
                SendFailure::Rejected
            } else {
                SendFailure::Failed
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_tls_and_loopback_plaintext_only() {
        let from = "bosco@example.test";
        for url in [
            "smtps://user:pass@mail.example.test:465",
            "smtp://user:pass@mail.example.test:587?tls=required",
            "smtp://127.0.0.1:2525",
            "smtp://[::1]:25",
            "smtp://localhost:25",
        ] {
            assert!(Mailer::new(url, from).is_ok(), "accepted: {url}");
        }
        for (url, error) in [
            (
                "smtp://user:pass@mail.example.test:25",
                MailConfigError::Plaintext,
            ),
            (
                "smtp://mail.example.test:587?tls=required&tls=opportunistic",
                MailConfigError::Plaintext,
            ),
            (
                "smtp://mail.example.test:587?tls=opportunistic",
                MailConfigError::Plaintext,
            ),
            ("http://mail.example.test", MailConfigError::Url),
            ("not a url", MailConfigError::Url),
            ("smtps://", MailConfigError::Url),
        ] {
            assert_eq!(Mailer::new(url, from).err(), Some(error), "refused: {url}");
        }
        let refused = Mailer::new("smtps://mail.example.test", "not an address");
        assert_eq!(refused.err(), Some(MailConfigError::From), "SMTP_FROM");
    }

    #[test]
    fn neither_errors_nor_debug_show_the_password() {
        let url = "smtp://user:s3cret@mail.example.test:25";
        let error = Mailer::new(url, "bosco@example.test").err().unwrap();
        assert!(!error.to_string().contains("s3cret"), "error");
        let mailer = Mailer::new("smtps://user:s3cret@mail.example.test", "b@example.test");
        let shown = format!("{:?}", mailer.unwrap());
        assert!(!shown.contains("s3cret"), "debug: {shown}");
    }
}
