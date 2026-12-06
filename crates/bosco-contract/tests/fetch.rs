//! The core's guarded feed fetch against an in-process HTTP server on loopback (no external
//! service): success, conditional 304, redirects (followed, to a private address, too many),
//! oversize bodies and the timeout. The fetcher is the test-support one, which lets loopback
//! (and only loopback) through; the production fetcher refuses it (unit tests in `fetch.rs`).

#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bosco_contract::{FeedFetcher, FeedValidators, FetchError, FetchOutcome, MAX_FEED_BYTES};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const FEED: &str = "<rss version=\"2.0\"><channel><title>t</title></channel></rss>";
const ETAG: &str = "\"v1\"";
const LAST_MODIFIED: &str = "Sat, 05 Dec 2026 10:00:00 GMT";

type Heads = Arc<Mutex<Vec<String>>>;

/// A minimal HTTP/1.1 server: one request per connection, answered by path; it records every
/// request head.
async fn start_server() -> (SocketAddr, Heads) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&heads);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(answer(socket, Arc::clone(&store)));
        }
    });
    (address, heads)
}

async fn answer(mut socket: TcpStream, heads: Heads) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if socket.read(&mut byte).await.unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    heads.lock().unwrap().push(head.clone());
    let path = head.split(' ').nth(1).unwrap().to_owned();
    let conditional = head
        .to_ascii_lowercase()
        .contains(&format!("if-none-match: {ETAG}"));
    let response = match path.as_str() {
        "/feed" if conditional => "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".into(),
        "/feed" => format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/rss+xml\r\nETag: {ETAG}\r\n\
             Last-Modified: {LAST_MODIFIED}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n\
             {FEED}",
            FEED.len()
        ),
        "/moved" => redirect("/feed"),
        "/to-credentials" => redirect("http://user:secret@example.com/feed"),
        "/to-private" => redirect("http://10.0.0.1/feed"),
        "/to-metadata" => redirect("http://169.254.169.254/latest/meta-data/"),
        "/to-ftp" => redirect("ftp://example.com/feed"),
        "/loop" => redirect("/loop"),
        "/missing" => {
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
        }
        "/declared-large" => format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            MAX_FEED_BYTES + 1
        ),
        "/streamed-large" => {
            // No length: one byte past the cap, then the connection stays open. A fetch that
            // buffered everything before checking would wait for the end and time out.
            let header = "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
            if socket.write_all(header.as_bytes()).await.is_err() {
                return;
            }
            let chunk = vec![b'a'; 64 * 1024];
            let mut sent = 0;
            while sent <= MAX_FEED_BYTES {
                if socket.write_all(&chunk).await.is_err() {
                    return;
                }
                sent += chunk.len();
            }
            tokio::time::sleep(Duration::from_secs(30)).await;
            return;
        }
        "/slow" => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            return;
        }
        other => panic!("unexpected path {other}"),
    };
    // The client may hang up first (a refused redirect, for example): nothing to check then.
    if socket.write_all(response.as_bytes()).await.is_ok() {
        socket.shutdown().await.ok();
    }
}

fn redirect(location: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn fetcher() -> FeedFetcher {
    FeedFetcher::allowing_loopback_for_tests(Duration::from_secs(2))
}

#[tokio::test]
async fn fetches_a_feed_with_its_validators_and_only_the_feed_reader_headers() {
    let (address, heads) = start_server().await;
    let outcome = fetcher()
        .fetch(
            &format!("http://{address}/feed"),
            &FeedValidators::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        outcome,
        FetchOutcome::Body {
            bytes: FEED.as_bytes().to_vec(),
            etag: Some(ETAG.into()),
            last_modified: Some(LAST_MODIFIED.into()),
            final_url: format!("http://{address}/feed"),
        },
        "body and validators"
    );
    let head = heads.lock().unwrap()[0].to_ascii_lowercase();
    assert!(head.contains("user-agent: bosco feed reader\r\n"), "{head}");
    for absent in ["cookie", "referer", "authorization", "if-none-match"] {
        assert!(!head.contains(absent), "no {absent} header: {head}");
    }
}

// A host name goes through the fetcher's own resolution and pinning (the client resolves
// nothing itself).
#[tokio::test]
async fn fetches_by_host_name_through_the_pinned_addresses() {
    let resolved: Vec<SocketAddr> = tokio::net::lookup_host("localhost:0")
        .await
        .unwrap()
        .collect();
    // The server listens on 127.0.0.1 only; the fetcher refuses a name it cannot reach that way.
    if !resolved.iter().any(|address| address.ip().is_ipv4()) {
        eprintln!("skipped: localhost resolves to IPv6 only here ({resolved:?})");
        return;
    }
    let (address, _) = start_server().await;
    let url = format!("http://localhost:{}/feed", address.port());
    let outcome = fetcher().fetch(&url, &FeedValidators::default()).await;
    assert!(
        matches!(outcome, Ok(FetchOutcome::Body { .. })),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_conditional_get_answers_not_modified() {
    let (address, heads) = start_server().await;
    let validators = FeedValidators {
        etag: Some(ETAG.into()),
        last_modified: Some(LAST_MODIFIED.into()),
    };
    let outcome = fetcher()
        .fetch(&format!("http://{address}/feed"), &validators)
        .await;
    assert_eq!(outcome, Ok(FetchOutcome::NotModified), "304");
    let head = heads.lock().unwrap()[0].to_ascii_lowercase();
    assert!(
        head.contains(&format!(
            "if-modified-since: {}",
            LAST_MODIFIED.to_ascii_lowercase()
        )),
        "{head}"
    );
}

#[tokio::test]
async fn follows_a_redirect_and_reports_the_final_url() {
    let (address, _) = start_server().await;
    let outcome = fetcher()
        .fetch(
            &format!("http://{address}/moved"),
            &FeedValidators::default(),
        )
        .await
        .unwrap();
    let FetchOutcome::Body { final_url, .. } = outcome else {
        panic!("a body after the redirect");
    };
    assert_eq!(final_url, format!("http://{address}/feed"), "final url");
}

#[tokio::test]
async fn sends_the_validators_to_the_first_url_only() {
    let (address, heads) = start_server().await;
    let validators = FeedValidators {
        etag: Some("\"other\"".into()),
        last_modified: None,
    };
    let outcome = fetcher()
        .fetch(&format!("http://{address}/moved"), &validators)
        .await;
    assert!(
        matches!(outcome, Ok(FetchOutcome::Body { .. })),
        "{outcome:?}"
    );
    let heads = heads.lock().unwrap();
    assert!(
        heads[0].to_ascii_lowercase().contains("if-none-match"),
        "first hop"
    );
    assert!(
        !heads[1].to_ascii_lowercase().contains("if-none-match"),
        "redirect target"
    );
}

#[tokio::test]
async fn refuses_redirects_to_private_addresses_other_schemes_and_loops() {
    let (address, heads) = start_server().await;
    for (path, expected) in [
        ("/to-private", FetchError::ForbiddenAddress),
        ("/to-metadata", FetchError::ForbiddenAddress),
        ("/to-ftp", FetchError::InvalidUrl),
        ("/to-credentials", FetchError::InvalidUrl),
        ("/loop", FetchError::TooManyRedirects),
        ("/missing", FetchError::Status(404)),
    ] {
        let outcome = fetcher()
            .fetch(
                &format!("http://{address}{path}"),
                &FeedValidators::default(),
            )
            .await;
        assert_eq!(outcome, Err(expected), "{path}");
    }
    // The loop: the first request and three followed redirects, then it stops.
    let loops = heads
        .lock()
        .unwrap()
        .iter()
        .filter(|head| head.starts_with("GET /loop "))
        .count();
    assert_eq!(loops, 4, "requests on the loop");
}

#[tokio::test]
async fn refuses_a_body_over_the_cap_declared_or_streamed() {
    let (address, _) = start_server().await;
    for path in ["/declared-large", "/streamed-large"] {
        let outcome = fetcher()
            .fetch(
                &format!("http://{address}{path}"),
                &FeedValidators::default(),
            )
            .await;
        assert_eq!(outcome, Err(FetchError::TooLarge), "{path}");
    }
}

#[tokio::test]
async fn gives_up_after_the_timeout() {
    let (address, _) = start_server().await;
    let started = std::time::Instant::now();
    let outcome = FeedFetcher::allowing_loopback_for_tests(Duration::from_millis(300))
        .fetch(
            &format!("http://{address}/slow"),
            &FeedValidators::default(),
        )
        .await;
    assert_eq!(outcome, Err(FetchError::Timeout), "slow server");
    assert!(started.elapsed() < Duration::from_secs(5), "bounded wait");
}

#[tokio::test]
async fn the_test_fetcher_still_refuses_every_other_private_address() {
    for url in [
        "http://10.0.0.1/",
        "http://192.168.0.1/",
        "http://[fd00::1]/",
    ] {
        let outcome = fetcher().fetch(url, &FeedValidators::default()).await;
        assert_eq!(outcome, Err(FetchError::ForbiddenAddress), "{url}");
    }
}
