---
type: specification
title: Feeds module - functional and data specification
description: Personal RSS, Atom and JSON feeds (Veille). Feed and item rules, routes under /api/modules/feeds, hourly refresh job, retention, GDPR.
tags: [module, feeds, gdpr, specification]
sources:
  - id: feeds-source-lib
    resource: repo://modules/feeds/src/lib.rs
  - id: feeds-source-routes
    resource: repo://modules/feeds/src/routes.rs
  - id: feeds-source-jobs
    resource: repo://modules/feeds/src/jobs.rs
  - id: feeds-source-registry
    resource: repo://crates/bosco-api/src/modules.rs
  - id: feeds-source-tests
    resource: repo://crates/bosco-api/tests/feeds
  - id: openwiki-source-8c1fc4726bfd5b8c2e58899c
    resource: repo://apps/web/src/feeds/feeds-panel.tsx
  - id: openwiki-source-988031324509e36a30fb18cd
    resource: repo://apps/web/test/feeds.test.tsx
  - id: openwiki-source-4087cd7a62b8d78d3e42c6da
    resource: repo://crates/bosco-api/src/app.rs
  - id: openwiki-source-f3e1fd25fbfd3f3497fb45a3
    resource: repo://crates/bosco-api/src/openapi.rs
  - id: openwiki-source-27d67db97413b721c2bf2a9c
    resource: repo://crates/bosco-api/tests/feeds/main.rs
  - id: openwiki-source-1df847f2b62bfb94f5c848bd
    resource: repo://modules/feeds/src/items.rs
  - id: openwiki-source-6df27d0119a9c11b81236d91
    resource: repo://modules/feeds/src/parse.rs
  - id: openwiki-source-f1bd130ad07a04b5eaa78545
    resource: repo://modules/feeds/src/store.rs
generated: { by: "claude-code", at: "2026-12-08T20:19:15.075Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-08T20:19:15.075Z
---

# Feeds module

User guide: `docs/feeds.en.md` and `docs/feeds.fr.md`. Enabled with
`BOSCO_MODULES=...,feeds`. Manifest rights: `jobs` and `fetch`. Content is
public, stored in plaintext in the `module_feeds` schema.

## Rules

- A feed belongs to one manager; another manager's feed answers 404
  `feed_not_found`. At most 50 feeds per manager (409 `too_many_feeds`); a
  repeated URL is 409 `feed_exists`; the URL fragment is dropped before that
  check and the insert, so `...#a` and `...` are one feed.
- Routes under `/api/modules/feeds`: `GET feeds`, `POST feeds {url}` (fetched
  at once), `PATCH feeds/{id} {title?, paused?}` (resume refreshes at once),
  `DELETE feeds/{id}`, `POST feeds/{id}/refresh`, `GET items?feed&unread`
  (500 newest), `POST items/read {ids}` or `{feed}` -> `{marked}`.
- A failed add answers 422 with `code`: `invalid_url`, `forbidden_address`,
  `insecure_redirect`, `too_many_redirects`, `too_large`, `timeout`,
  `http_status` (+ `status`), `network`, `not_a_feed`. The guarded fetch is the
  core `fetch` contract (SSRF guard, https downgrade refused).
- Manual refresh: 202, once a minute per feed (429 `refresh_too_soon` with
  `Retry-After`); a paused feed is 409 `feed_paused`.
- Items: id = guid else link; plain text (HTML stripped, summary at most 2000
  characters); link kept only if http or https; 200 newest per feed; entries
  older than 90 days are not stored. Parsing uses `feed-rs` (MIT).

## Refresh job

Hourly job per feed, a chain numbered by a generation (a stale generation
stops). Each run queues the next with `CoreContract::enqueue_in_after`. It
sends a conditional GET (ETag, Last-Modified); when the fetch ended on another
address than the stored URL (a redirect), no validators are saved. 24 failures in a row pause the
feed (the last error `code` is shown). Each refresh deletes read items older
than 90 days.

## GDPR and retention

- Purge hook (`MODULE_RETENTION_DAYS=feeds:<days>`): deletes read items older
  than the retention, never younger than 90 days.
- Export of a manager about themselves: `modules.feeds = {feeds: [{url,
  title}]}`, no items. Erasing a manager deletes their feeds and items.
- Nothing about the people managed; no handover.

## Web page

`apps/web/src/feeds/`, route `#feeds`, sidebar entry "Veille"/"Feeds" only
when the module is enabled (the e2e sets `BOSCO_MODULES` with feeds). "To
read": unread items newest first, feed filter, mark one or all of a feed
(all shown when none picked); links open in a new tab, http(s) only; summary
as plain text. "Your feeds": follow by address (one translated message per
422/409 `code`), rename, pause/resume, refresh now, delete after a
confirmation, last fetch error per feed. Home card "Needs your attention:
feeds" with the unread count. Tests: `apps/web/test/feeds.test.tsx`.

## Tests

`crates/bosco-api/tests/feeds`: routes, rights, refresh, GDPR, against a real
Postgres and a loopback fetcher injected with `ModuleServices::with_fetcher`
(`build_app_with_fetcher`), test-only.
