---
type: specification
title: Feeds module - functional and data specification
description: Personal RSS, Atom and JSON feeds (Veille). Feed and item rules, routes under /api/modules/feeds, hourly refresh job, retention, GDPR.
tags: [module, feeds, gdpr, specification]
sources:
  - id: openwiki-source-8c1fc4726bfd5b8c2e58899c
    resource: repo://apps/web/src/feeds/feeds-panel.tsx
  - id: openwiki-source-9792f6c6d567b69bb5cec84b
    resource: repo://apps/web/src/feeds/unread-card.tsx
  - id: openwiki-source-988031324509e36a30fb18cd
    resource: repo://apps/web/test/feeds.test.tsx
  - id: openwiki-source-05f7d82bfd93bf38e9a13c4c
    resource: repo://crates/bosco-api/Cargo.toml
  - id: openwiki-source-80681a673d312ceb97f5e0e4
    resource: repo://crates/bosco-api/tests/feeds/fixture.rs
  - id: openwiki-source-2a80a9f37d1c03dde910fbd7
    resource: repo://modules/feeds/migrations/0001_scheduled_generation.sql
  - id: openwiki-source-e8f9cafcdcc82dbc0dc758de
    resource: repo://modules/feeds/src/jobs.rs
  - id: openwiki-source-05d8215e2bfcb096d91ca36b
    resource: repo://modules/feeds/src/lib.rs
  - id: openwiki-source-6df27d0119a9c11b81236d91
    resource: repo://modules/feeds/src/parse.rs
  - id: openwiki-source-1ad72efe29347f8bcab4de29
    resource: repo://modules/feeds/src/routes.rs
  - id: openwiki-source-f1bd130ad07a04b5eaa78545
    resource: repo://modules/feeds/src/store.rs
generated: { by: "claude-code", at: "2026-12-08T06:32:38.689Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-10T20:28:33.252Z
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

Hourly job per feed, a chain numbered by the feed's `generation` (a job
older than the feed's generation stops; pausing, resuming and a manual
refresh bump it, so only one chain stays live; a paused feed's queued run
does nothing). Each run queues the next with `CoreContract::enqueue_in_after`,
once per generation: the column `feed.scheduled_generation` (migration
`0001_scheduled_generation.sql`) records the newest successor queued, a run
updates it under the row lock and enqueues only when it was below the next
generation. A retried run so queues no twin, and twins of one generation
(after a crash between the job commit and the module commit) queue a single
successor between them. It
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
