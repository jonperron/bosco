# DORA module

The DORA module shows the four DORA delivery metrics for each team you own,
fed by your CI: deployment frequency, lead time, change failure rate and time
to restore, plus the rework rate. Figures are per team; nothing names a person.

## Enabling

Set `BOSCO_MODULES=...,dora` (see [modules](modules.en.md)). The module holds the
rights `people:read` and `ingest`. The web page is a later change; for now the
module is used through its API.

## Tokens

A CI job pushes with a token tied to one team. Under `/api/modules/dora`, for
signed-in managers:

- `POST tokens` `{teamId, label}` (label 1 to 100 characters): 201 with the
  `token`, shown once (`Cache-Control: no-store`); only its SHA-256 is stored.
- `GET tokens?team=`: `[{id, teamId, label, createdAt, lastUsedAt}]`.
- `DELETE tokens/{id}`: 204. The row is deleted and the token answers 401 at once.

A team owned by someone else answers 404.

## Pushing from CI

Under `/api/ingest/modules/dora`, with `Authorization: Bearer <token>`. A
missing, unknown or revoked token gets the same 401. Production deployments
only. Both routes answer 204.

- `POST deployments`: `externalId` (1 to 200), `service` (1 to 100), `deployedAt`
  (RFC 3339), `outcome` (`success` or `failure`), `rework` (bool), optional
  `url` (https with a host of letters, digits, dots and dashes, an optional port of 1 to 5 digits, no userinfo, at most 2000 printable ASCII
  characters), optional `changes` (0 to 1000 of `{sha, committedAt}`: `sha` 7 to
  64 hex characters, `committedAt` not after `deployedAt`).
- `POST incidents`: `externalId`, `service`, `startedAt`, optional `resolvedAt`
  (not before `startedAt`), optional `url`.

A post upserts on (team, `externalId`): it replaces the row, changes included.
Text fields refuse control and format characters. No field may name a person:
unknown fields are refused (an `author` or a `title` gives 400 and nothing is
stored). The body is capped at 100 KiB, and writes are limited per IP (429 with
`Retry-After`).

```sh
curl -X POST "$BOSCO_URL/api/ingest/modules/dora/deployments" \
  -H "Authorization: Bearer $DORA_TOKEN" -H "Content-Type: application/json" \
  -d '{"externalId":"run-42","service":"web","deployedAt":"2026-12-06T10:00:00Z",
       "outcome":"success","rework":false,
       "changes":[{"sha":"3f2a9c1","committedAt":"2026-12-06T08:30:00Z"}]}'
```

GitHub Actions step (secret `DORA_TOKEN`, secret `BOSCO_URL`):

```yaml
- name: Report deployment to Bosco
  run: |
    curl --fail -X POST "$BOSCO_URL/api/ingest/modules/dora/deployments" \
      -H "Authorization: Bearer $DORA_TOKEN" -H "Content-Type: application/json" \
      -d "{\"externalId\":\"${{ github.run_id }}\",\"service\":\"web\",
           \"deployedAt\":\"$(date -u +%Y-%m-%dT%H:%M:%SZ)\",
           \"outcome\":\"success\",\"rework\":false,
           \"url\":\"${{ github.server_url }}/${{ github.repository }}/actions/runs/${{ github.run_id }}\",
           \"changes\":[{\"sha\":\"${{ github.sha }}\",\"committedAt\":\"$(git log -1 --format=%cI)\"}]}"
  env:
    BOSCO_URL: ${{ secrets.BOSCO_URL }}
    DORA_TOKEN: ${{ secrets.DORA_TOKEN }}
```

## Reading the metrics

Under `/api/modules/dora`, for the team's owner (`team=`). `from` and `to` are
`YYYY-MM-DD` dates in UTC, both included; by default the last 28 days ending
today, at most 366 days.

- `GET overview?team&from&to`: `deploymentFrequency` (per week), `leadTime`
  (median seconds from commit to deploy, over the changes), `changeFailureRate`,
  `reworkRate` (0 to 1, over the deployments) and `timeToRestore` (median
  seconds over the incidents resolved in the period). Each is `{value, rows}`;
  `value` is null when `rows` is 0. Medians use Postgres `percentile_cont`.
- `GET deployments?team&from&to`: newest first, at most 500 (`truncated` says
  more exist), each with its first 100 changes and `changeCount`.
- `GET incidents?team&from&to`: `resolved`, exactly the incidents
  `timeToRestore` rests on (resolved in the period, newest resolution first:
  its length is the metric's `rows`), and `open`, the incidents started before
  the end of the period and not resolved by then (newest first), which the
  metric does not count. Each list holds at most 500, with `resolvedTruncated`
  and `openTruncated`.

## GDPR

Exporting a manager adds their tokens' team, label and dates (never the token).
Erasing a manager deletes all the tokens, deployments, changes and incidents of
their teams. There is no retention purge in v1.

## Not in v1

Pulling from GitHub or GitLab, performance tiers, a per-service breakdown,
charts, alerts, a retention purge, and non-production environments.
