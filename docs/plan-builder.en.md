# Plan builder (career module)

The plan builder turns a gap analysis into a saved plan for one person: skills
to grow, training items and a 1:1 agenda item. This page covers the API; the
web screens follow. Only the person's current manager uses it (404
otherwise). Related: [training plan](training-plan.en.md).

## Gap analysis

`GET /api/modules/career/people/:personId/plan-builder/gap?pathId&currentLevelId&targetLevelId`

One row per competency of the path, in path order: `selfLevel`,
`managerLevel`, `assessedOn`, `expectedLevel` at the target level,
`gap = expectedLevel - min(selfLevel, managerLevel)`, and `talkItThrough`
when self and manager levels differ by 1 or more. `currentLevelId` must be on
the path and is echoed; it does not change the numbers.

A competency with no assessment, or with no expected level at the target,
gets `gap: null` and cannot be picked. Assess it first with
`PUT people/:personId/assessments/:competencyId` (see
[training plan](training-plan.en.md)).

## Saving

`POST /api/modules/career/people/:personId/plan-builder` with `pathId`,
`currentLevelId`, `targetLevelId`, `competencyIds` (0 to 4, unique),
`trainingItems` (0 to 20, the fields of a training item without `draft`) and
`agendaText` (1 to 500). Answer 201: `skills`, `trainingItems`,
`oneOnOneId`, `agendaItemId`.

Everything is checked first, then written in one transaction; any refusal
writes nothing.

- Picked skills become draft skills: now = min(self, manager), target =
  expected level. A skill already there, even confirmed, is replaced and
  becomes a draft again.
- Training items are inserted as drafts, with the checks of
  `POST training-items`.
- One agenda item (source `plan_builder`) is added to your current or next
  1:1: your earliest active 1:1 with the person scheduled from the start of
  today (database time zone), else a new 1:1 scheduled now.
- The agenda text is encrypted with your key before any write.

Saving is not idempotent: a second save upserts the same skills, adds the
training items again and adds a second agenda item. The screen should
disable the submit button while saving. Two saves racing with no 1:1 can
each create one.

## Error codes

409: `skill_not_pickable` (not on the path, or no positive gap),
`too_many_training_items`, `too_many_items` (the 1:1 agenda is full),
`one_on_one_read_only` (handed over meanwhile), `no_manager_key`; 404:
`team_not_found`, `competency_not_found`; 400: `budget_team_required`;
501: `encryption_not_configured`.

## GDPR

No new data: the export and the erasure already cover skills, training items
and 1:1 agenda items.
