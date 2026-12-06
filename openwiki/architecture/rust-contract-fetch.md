---
type: subsystem
title: "Feed fetch in Rust (bosco-contract)"
description: The core's outbound feed fetch behind the module right fetch - CoreContract::fetch_feed, its SSRF guard (public addresses only, pinned connection, manual redirects, size and time caps), the conditional GET validators, the outcomes and the fixed-text errors.
tags: [rust, contract, modules, fetch, ssrf, feeds]
sources:
  - resource: repo://crates/bosco-contract/src/fetch.rs
  - resource: repo://crates/bosco-contract/src/fetch/address.rs
  - resource: repo://crates/bosco-contract/src/module/contract/fetch.rs
  - resource: repo://crates/bosco-contract/src/module/mod.rs
  - resource: repo://crates/bosco-contract/tests/fetch.rs
---
# Feed fetch in Rust (bosco-contract)

A module never opens its own outbound connection. The right `fetch` (manifest name `fetch`, no configuration, startup refuses nothing) gives `CoreContract::fetch_feed(url, &FeedValidators) -> Result<FetchOutcome, ContractError>`, so the SSRF guard lives in one place.

## The guard

- http and https only; a URL with credentials is refused.
- Every hop's host is resolved and refused unless all its addresses are public (`fetch/address.rs`); the request then connects to exactly the addresses checked, so DNS rebinding cannot swap them.
- No proxy. Redirects are followed by hand, at most `MAX_FEED_REDIRECTS` (3), each hop checked again.
- `FEED_FETCH_TIMEOUT` (10 s) for the whole fetch; the body is capped at `MAX_FEED_BYTES` (2 MiB) while it streams.
- `User-Agent: Bosco feed reader`; no cookies, no referer, nothing about the install or the manager.
- The validators go to the first URL only.

## Input and outcome

`FeedValidators { etag, last_modified }` become `If-None-Match` and `If-Modified-Since`. `FetchOutcome::NotModified` is a 304; `FetchOutcome::Body { bytes, etag, last_modified, final_url }` is a 2xx body with the validators to send next time and the URL after redirects.

## Errors

`ContractError::Fetch(FetchError)` with `InvalidUrl`, `ForbiddenAddress`, `TooManyRedirects`, `TooLarge`, `Timeout`, `Status(u16)`, `Network`. The texts are fixed and hold no URL, address or server text, so a module may show them.

## Tests

`FeedFetcher::allowing_loopback_for_tests(Duration)`, behind the `test-support` cargo feature, lets tests reach a loopback server (loopback only). `crates/bosco-contract/tests/fetch.rs` covers the guard.
