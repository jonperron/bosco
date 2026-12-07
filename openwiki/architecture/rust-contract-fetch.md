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
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---
# Feed fetch in Rust (bosco-contract)

The guard applies to `CoreContract::fetch_feed`. Modules are trusted in-process Rust code, not sandboxed, so they could open sockets themselves; they must use `fetch_feed` for any user-supplied URL. The right `fetch` (manifest name `fetch`, no configuration, startup refuses nothing) gives `CoreContract::fetch_feed(url, &FeedValidators) -> Result<FetchOutcome, ContractError>`, so the SSRF guard lives in one place.

## The guard

- http and https only; a URL with credentials is refused.
- Every hop's host is resolved and refused unless all its addresses are public (`fetch/address.rs`; the cloud metadata address and Azure's 168.63.129.16 are refused too); the request then connects to exactly the addresses checked, so DNS rebinding cannot swap them.
- No proxy. Redirects are followed by hand, at most `MAX_FEED_REDIRECTS` (3), each hop checked again; a redirect from https to http is refused (`InsecureRedirect`).
- At most `MAX_LOOKUPS` (16) name lookups run at once install-wide, so a stalled resolver cannot fill the blocking pool.
- `FEED_FETCH_TIMEOUT` (10 s) for the whole fetch; the body is capped at `MAX_FEED_BYTES` (2 MiB) while it streams.
- `User-Agent: Bosco feed reader`; no cookies, no referer, nothing about the install or the manager.
- The validators go to the first URL only.

## Input and outcome

`FeedValidators { etag, last_modified }` become `If-None-Match` and `If-Modified-Since`. `FetchOutcome::NotModified` is a 304; `FetchOutcome::Body { bytes, etag, last_modified, final_url }` is a 2xx body with the validators to send next time and the URL after redirects.

## Errors

`ContractError::Fetch(FetchError)` with `InvalidUrl`, `ForbiddenAddress`, `TooManyRedirects`, `InsecureRedirect`, `TooLarge`, `Timeout`, `Status(u16)`, `Network`. The texts are fixed and hold no URL, address or server text, so a module may show them.

## Tests

`FeedFetcher::allowing_loopback_for_tests(Duration)`, behind the `test-support` cargo feature, lets tests reach a loopback server (loopback only). `crates/bosco-contract/tests/fetch.rs` covers the guard.
