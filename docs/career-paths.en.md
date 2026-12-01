# Career paths (career module)

Career paths are shared by the whole install: any signed-in manager reads
and edits them. They are not encrypted (they describe roles, not people).
This slice is API only, under `/api/modules/career/` (see
`apps/api/openapi.json`); the screens come later.

## What a path holds

- A path has ordered levels and ordered competencies (name, short hint).
- A matrix cell links one level and one competency: an expected level 1 to 5
  and a description.
- Routes: career-paths (list, create, read, rename, remove); levels and
  competencies (add, rename, reorder, remove); matrix cells (read, upsert).
- Every change records `edited_by` and `edited_at` on the changed row and on
  its path.
- Removing a level or a competency removes its cells; removing a path
  removes everything in it.

## Limits

200 paths; 20 levels and 100 competencies per path. Name 200 characters,
hint 500, description 2000.

## Writes

Validated bodies and the per-account write limit (429). Errors carry stable
codes: `path_not_found`, `level_not_found`, `competency_not_found`,
`cell_not_found`, `order_changed` (the order sent is stale), `too_many_paths`,
`too_many_levels`, `too_many_competencies`, and `path_busy` (503 with a
`Retry-After` header: another edit of the path is running, retry).

## Deleting what is in use

A path, level or competency that people still use cannot be removed (409):
`path_in_use`, `level_in_use`, `competency_in_use`. See
[training plan](training-plan.en.md).

## GDPR

The module's export hook lists the rows a person last edited
(`edited_by`). When that manager is erased, the paths stay and `edited_by`
becomes null: `editedBy` is nullable in the career paths responses.
