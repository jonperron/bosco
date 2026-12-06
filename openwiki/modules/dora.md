---
type: specification
title: DORA module - functional and data specification
description: DORA delivery metrics per owned team, pushed by CI with per-team bearer tokens. Routes under /api/modules/dora and /api/ingest/modules/dora, validation, metric rules, GDPR.
tags: [module, dora, ingest, gdpr, specification]
sources:
  - id: dora-source-lib
    resource: repo://modules/dora/src/lib.rs
  - id: dora-source-ingest
    resource: repo://modules/dora/src/ingest.rs
  - id: dora-source-metrics
    resource: repo://modules/dora/src/metrics.rs
  - id: dora-source-tokens
    resource: repo://modules/dora/src/tokens.rs
  - id: dora-source-tests
    resource: repo://crates/bosco-api/tests/dora
generated: { by: "claude-code", at: "2026-12-06T00:00:00.000Z" }
---

# DORA module

User guide: `docs/dora.en.md` and `docs/dora.fr.md`. Enabled with
`BOSCO_MODULES=...,dora`. Manifest rights: `people:read` and `ingest`.

## Rules

- Team figures only. DTOs refuse unknown fields, so no payload can carry a
  person (`author`, `title`: 400, nothing stored). Text fields refuse control
  and format characters.
- Session routes under `/api/modules/dora`: `POST tokens` (`teamId`, `label`
  1-100; 201, `token` shown once, `Cache-Control: no-store`, only the SHA-256
  stored), `GET tokens?team`, `DELETE tokens/{id}` (204, the token answers 401
  at once). Another manager's team answers 404.
- Ingest under `/api/ingest/modules/dora`, `Authorization: Bearer <token>`;
  missing, unknown or revoked: the same 401. `POST deployments` and `POST
  incidents` answer 204 and upsert on (team, `externalId`), replacing the row
  and its changes. Production only. Body cap 100 KiB, per-IP write limit with
  `Retry-After`.
- Deployment: `externalId` 1-200, `service` 1-100, `deployedAt`, `outcome`
  success|failure, `rework`, optional https `url` (host of letters, digits, dots, dashes, optional port of 1-5 digits, no userinfo, at most
  2000 printable ASCII), optional `changes` (0-1000, `sha` 7-64 hex,
  `committedAt` at most `deployedAt`). Incident: `externalId`, `service`,
  `startedAt`, optional `resolvedAt` (not before `startedAt`), optional `url`.

## Metrics

`GET overview?team&from&to`: dates `YYYY-MM-DD` UTC, both included, default the
last 28 days ending today, at most 366 days. `deploymentFrequency` (per week),
`leadTime` (median seconds commit to deploy over the changes,
`percentile_cont`), `changeFailureRate`, `reworkRate` (0-1 over deployments),
`timeToRestore` (median over incidents resolved in the period). Each
`{value, rows}`; `value` null when `rows` is 0. `GET deployments` (newest first,
at most 500, `truncated`, first 100 changes plus `changeCount`) and `GET
incidents`: `resolved` (exactly the rows `timeToRestore` counts, same bounds,
newest resolution first) and `open` (started before the period's end, not
resolved by then; not counted), each at most 500 with `resolvedTruncated` /
`openTruncated`.

## GDPR

Export of a manager: their tokens' team, label and dates, never the token.
Erasing a manager deletes all the tokens, deployments, changes and incidents of
their teams. No retention purge in v1 (`purge: false`).

## Not in v1

Pulling from GitHub or GitLab, performance tiers, per-service breakdown,
charts, alerts, retention purge, non-production environments. An
`openwiki --update` would add the claims.

## Web page

`#dora` in `apps/web/src/dora/`, sidebar entry "DORA" when the module is
enabled. Team picker and From/To dates (default last 28 days UTC).
- `dora-panel.tsx`: the page; five figures, each with its row count and "No
  data" (never 0) when there are no rows; clicking one lists its rows.
- `metric-rows.tsx`: deployments (date, service, outcome, rework, shas with
  "and N more", CI run link) or, for time to restore, incidents; only https
  links are clickable, in a new tab.
- `tokens-panel.tsx`: create with a label, token shown once with copy buttons
  (token, curl command, GitHub Actions step); list with last used ("Never");
  revoke after an inline confirmation.
- `format.ts`: durations in minutes, hours, days. `snippets.ts`: the curl and
  Actions texts from this install's address. `dora-api.ts`: typed API calls.

## Tests

`crates/bosco-api/tests/dora/` (tokens, ingest, metrics, GDPR, real Postgres).
See [modules](../architecture/modules.md).
