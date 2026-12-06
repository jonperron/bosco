//! The core's outbound feed fetch (right `fetch`): one guarded HTTP GET, so the SSRF guard lives
//! in one place. http and https only; every hop's host is resolved and refused unless all its
//! addresses are public, then the request connects to exactly the addresses checked (pinned, so
//! DNS rebinding cannot swap them); redirects are followed by hand, at most
//! [`MAX_FEED_REDIRECTS`]. [`FEED_FETCH_TIMEOUT`] for the whole fetch, the body capped at
//! [`MAX_FEED_BYTES`] while it streams, no proxy, no cookies, no referer, and nothing about the
//! install or the manager in the request.

mod address;

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Name, Resolve, Resolving};
use reqwest::header::{
    ETAG, HeaderValue, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION,
};
use reqwest::{Client, StatusCode, redirect};
use tokio::sync::Semaphore;
use url::{Host, Url};

/// Whole fetch, redirects and body included.
pub const FEED_FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// Largest feed body, in bytes; the fetch stops reading past it.
pub const MAX_FEED_BYTES: usize = 2 * 1024 * 1024;

/// Most redirects one fetch follows.
pub const MAX_FEED_REDIRECTS: usize = 3;

/// Most name lookups in flight at once, per fetcher (the core builds one, in `ModuleServices`).
/// When that many stall, name-based fetches time out until the resolver gives up.
const MAX_LOOKUPS: usize = 16;

/// The only identifying header sent.
const USER_AGENT: &str = "Bosco feed reader";

/// The validators of the last fetch, sent back as a conditional GET.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedValidators {
    /// The last `ETag`, sent as `If-None-Match`.
    pub etag: Option<String>,
    /// The last `Last-Modified`, sent as `If-Modified-Since`.
    pub last_modified: Option<String>,
}

/// What a fetch brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    /// 304: the feed has not changed since the validators sent.
    NotModified,
    /// A 2xx body, at most [`MAX_FEED_BYTES`], with the validators to send next time and the URL
    /// it came from after redirects.
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
        last_modified: Option<String>,
        final_url: String,
    },
}

/// Why a fetch failed. Fixed texts: no URL, address or server text, so a module may show them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    /// Not an absolute http or https URL with a host, or it carries credentials.
    #[error("The feed address is not a valid http or https URL.")]
    InvalidUrl,
    /// The host, or a redirect's, resolves to an address that is not public.
    #[error("The feed address points to a private or reserved network address.")]
    ForbiddenAddress,
    /// An https URL redirects to http: the feed would then travel without TLS.
    #[error("The feed redirects from https to http.")]
    InsecureRedirect,
    /// More than [`MAX_FEED_REDIRECTS`] redirects.
    #[error("The feed redirects too many times.")]
    TooManyRedirects,
    /// The body is larger than [`MAX_FEED_BYTES`].
    #[error("The feed is larger than the size limit.")]
    TooLarge,
    /// The fetch took longer than [`FEED_FETCH_TIMEOUT`].
    #[error("The feed took too long to answer.")]
    Timeout,
    /// The server answered another status than 2xx, 304 or a followed redirect.
    #[error("The feed server answered HTTP {0}.")]
    Status(u16),
    /// Name resolution, connection or TLS failed, or the transfer broke off.
    #[error("The feed server could not be reached.")]
    Network,
}

/// The guarded fetcher [`crate::ModuleServices`] lends the contract.
#[derive(Debug, Clone)]
pub struct FeedFetcher {
    timeout: Duration,
    /// Test servers listen on loopback; only the test-support constructor sets it.
    allow_loopback: bool,
    /// Bounds the name lookups in flight, a stalled one included (see `resolve`).
    lookups: Arc<Semaphore>,
}

impl FeedFetcher {
    /// The production fetcher: public addresses only, [`FEED_FETCH_TIMEOUT`].
    pub(crate) fn new() -> Self {
        Self {
            timeout: FEED_FETCH_TIMEOUT,
            allow_loopback: false,
            lookups: Arc::new(Semaphore::new(MAX_LOOKUPS)),
        }
    }

    /// Test-only: also lets loopback addresses through (and only those), with a shorter
    /// timeout, so tests can fetch from a local server. Compiled with the `test-support`
    /// feature only, which no build of the server enables; nothing in config or env reaches it.
    #[cfg(feature = "test-support")]
    pub fn allowing_loopback_for_tests(timeout: Duration) -> Self {
        Self {
            timeout,
            allow_loopback: true,
            lookups: Arc::new(Semaphore::new(MAX_LOOKUPS)),
        }
    }

    /// GETs `url`, conditionally when `validators` holds some.
    pub async fn fetch(
        &self,
        url: &str,
        validators: &FeedValidators,
    ) -> Result<FetchOutcome, FetchError> {
        let url = Url::parse(url).map_err(|_| FetchError::InvalidUrl)?;
        tokio::time::timeout(self.timeout, self.follow(url, validators))
            .await
            .unwrap_or(Err(FetchError::Timeout))
    }

    async fn follow(
        &self,
        mut url: Url,
        validators: &FeedValidators,
    ) -> Result<FetchOutcome, FetchError> {
        for hop in 0..=MAX_FEED_REDIRECTS {
            let client = self.pinned_client(&url).await?;
            let mut request = client.get(url.clone());
            // The validators belong to the URL asked for, so only its first request carries them.
            // One that is not a valid header value is left out: the GET is then plain, which
            // costs the source a full answer and nothing else.
            if hop == 0 {
                if let Some(etag) = validators.etag.as_deref().and_then(header_value) {
                    request = request.header(IF_NONE_MATCH, etag);
                }
                if let Some(since) = validators.last_modified.as_deref().and_then(header_value) {
                    request = request.header(IF_MODIFIED_SINCE, since);
                }
            }
            let response = request.send().await.map_err(transport)?;
            let status = response.status();
            if status == StatusCode::NOT_MODIFIED {
                return Ok(FetchOutcome::NotModified);
            }
            if is_followed_redirect(status) {
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or(FetchError::Status(status.as_u16()))?;
                url = next_hop(&url, location)?;
                continue;
            }
            if !status.is_success() {
                return Err(FetchError::Status(status.as_u16()));
            }
            return read_body(response, url).await;
        }
        Err(FetchError::TooManyRedirects)
    }

    /// A client that can reach only the checked addresses of `url`'s host: an IP literal is
    /// checked as is, a name is resolved here and pinned, so the connection uses the very
    /// addresses checked.
    async fn pinned_client(&self, url: &Url) -> Result<Client, FetchError> {
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(FetchError::InvalidUrl);
        }
        let port = url.port_or_known_default().ok_or(FetchError::InvalidUrl)?;
        let builder = Client::builder()
            .redirect(redirect::Policy::none())
            .no_proxy()
            .referer(false)
            .user_agent(USER_AGENT)
            // Fails closed: a name reqwest would resolve outside the pinned one gets no address.
            .dns_resolver(Arc::new(NoResolution));
        let builder = match url.host().ok_or(FetchError::InvalidUrl)? {
            Host::Ipv4(ip) => {
                self.check(&[SocketAddr::new(IpAddr::V4(ip), port)])?;
                builder
            }
            Host::Ipv6(ip) => {
                self.check(&[SocketAddr::new(IpAddr::V6(ip), port)])?;
                builder
            }
            Host::Domain(domain) => {
                let addresses = self.resolve(domain.to_owned(), port).await?;
                self.check(&addresses)?;
                builder.resolve_to_addrs(domain, &addresses)
            }
        };
        builder.build().map_err(|_| FetchError::Network)
    }

    /// Resolves `domain` with the system resolver on a blocking thread. That thread outlives
    /// the fetch's timeout when the resolver stalls, so it keeps its permit until it ends: at
    /// most [`MAX_LOOKUPS`] blocking threads ever wait on lookups.
    async fn resolve(&self, domain: String, port: u16) -> Result<Vec<SocketAddr>, FetchError> {
        let permit = Arc::clone(&self.lookups)
            .acquire_owned()
            .await
            .map_err(|_| FetchError::Network)?;
        let addresses = tokio::task::spawn_blocking(move || {
            let addresses = (domain.as_str(), port).to_socket_addrs();
            drop(permit);
            addresses
        })
        .await
        .map_err(|_| FetchError::Network)?
        .map_err(|_| FetchError::Network)?
        .collect::<Vec<_>>();
        if addresses.is_empty() {
            return Err(FetchError::Network);
        }
        Ok(addresses)
    }

    /// Refuses the whole host when any of its addresses is not public: a name that also points
    /// inside is not fetched at all.
    fn check(&self, addresses: &[SocketAddr]) -> Result<(), FetchError> {
        let allowed = |ip: IpAddr| {
            address::is_public(ip) || (self.allow_loopback && ip.to_canonical().is_loopback())
        };
        if addresses.iter().all(|address| allowed(address.ip())) {
            Ok(())
        } else {
            Err(FetchError::ForbiddenAddress)
        }
    }
}

/// The client's resolver: every lookup fails, so only the pinned addresses are ever used.
struct NoResolution;

impl Resolve for NoResolution {
    fn resolve(&self, _name: Name) -> Resolving {
        Box::pin(async { Err("no resolution outside the checked addresses".into()) })
    }
}

/// Where a redirect leads: `location` against `current`, never from https down to http.
fn next_hop(current: &Url, location: &str) -> Result<Url, FetchError> {
    let next = current.join(location).map_err(|_| FetchError::InvalidUrl)?;
    if current.scheme() == "https" && next.scheme() == "http" {
        return Err(FetchError::InsecureRedirect);
    }
    Ok(next)
}

fn header_value(raw: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(raw).ok()
}

fn is_followed_redirect(status: StatusCode) -> bool {
    matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308)
}

/// Reads the body chunk by chunk and stops as soon as it passes [`MAX_FEED_BYTES`].
async fn read_body(mut response: reqwest::Response, url: Url) -> Result<FetchOutcome, FetchError> {
    let max = u64::try_from(MAX_FEED_BYTES).unwrap_or(u64::MAX);
    if response.content_length().is_some_and(|length| length > max) {
        return Err(FetchError::TooLarge);
    }
    let text = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value: &HeaderValue| value.to_str().ok())
            .map(str::to_owned)
    };
    let (etag, last_modified) = (text(ETAG), text(LAST_MODIFIED));
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if bytes.len().saturating_add(chunk.len()) > MAX_FEED_BYTES {
            return Err(FetchError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(FetchOutcome::Body {
        bytes,
        etag,
        last_modified,
        final_url: url.into(),
    })
}

/// The kind only: reqwest's error text quotes the URL.
fn transport(error: reqwest::Error) -> FetchError {
    if error.is_timeout() {
        FetchError::Timeout
    } else {
        FetchError::Network
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_production_fetcher_refuses_loopback_and_bad_urls_before_connecting() {
        let fetcher = FeedFetcher::new();
        let none = FeedValidators::default();
        for (url, expected) in [
            ("http://127.0.0.1:1/feed", FetchError::ForbiddenAddress),
            ("http://[::1]:1/feed", FetchError::ForbiddenAddress),
            (
                "http://169.254.169.254/latest",
                FetchError::ForbiddenAddress,
            ),
            ("http://2130706433/", FetchError::ForbiddenAddress),
            ("http://localhost:1/", FetchError::ForbiddenAddress),
            ("ftp://example.com/feed", FetchError::InvalidUrl),
            ("file:///etc/passwd", FetchError::InvalidUrl),
            ("http://user:secret@example.com/", FetchError::InvalidUrl),
            ("not a url", FetchError::InvalidUrl),
        ] {
            assert_eq!(fetcher.fetch(url, &none).await, Err(expected), "{url}");
        }
    }

    #[test]
    fn a_redirect_never_drops_from_https_to_http() {
        let https = Url::parse("https://example.com/feed").unwrap();
        let http = Url::parse("http://example.com/feed").unwrap();
        assert_eq!(
            next_hop(&https, "http://example.com/rss"),
            Err(FetchError::InsecureRedirect),
            "https to http"
        );
        assert_eq!(
            next_hop(&https, "/rss").unwrap().as_str(),
            "https://example.com/rss",
            "relative stays https"
        );
        assert_eq!(
            next_hop(&http, "https://example.com/rss").unwrap().as_str(),
            "https://example.com/rss",
            "http to https"
        );
        assert_eq!(
            next_hop(&http, "http://[::1").err(),
            Some(FetchError::InvalidUrl),
            "unparsable location"
        );
    }

    #[test]
    fn errors_name_no_address() {
        let shown = FetchError::ForbiddenAddress.to_string();
        assert!(
            !shown.contains("127.") && !shown.contains("http:"),
            "{shown}"
        );
    }
}
