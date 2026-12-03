# Plan builder (career module)

The plan builder turns a gap analysis into a saved plan for one person: skills
to grow, training items and a 1:1 agenda item. The first part is the user guide to the
screens, the rest is the API reference. Only the person's current manager uses it (404
otherwise). Related: [training plan](training-plan.en.md).

## Using the screens

The "Plan builder" sidebar entry appears only when the career module is
enabled. Pick one of your people, then follow four steps. A "Build a plan"
button on the person's Training plan tab opens the builder for that person;
the training plan reloads after a save.

1. Person and target: the career path form (path, current level, target level
   required, target date). Next keeps it in the builder, saves nothing, and
   measures the gap.
2. Gap analysis: per competency, self level, manager level, expected level at
   the target and gap ("At level", "+1 level", "+n levels"). Rows where self
   and manager differ by 1 or more are highlighted: "talk it through before
   you pick". A row with no assessment or no expected level says why it cannot
   be picked. "Assess" on a row: type the self level (what the person said)
   and your own level (1 to 5); it replaces the last assessment, dated today,
   and the gap reloads (each assessment is saved at once).
3. Pick skills to grow: a checkbox only on rows with a positive gap, at most 4
   (the others are disabled at the cap). Other rows say why (at level, not
   assessed, no expected level). A message shows when nothing can be picked.
4. Agree in a 1:1: the picked skills (now -> target) and a 1:1 agenda item
   prefilled from them, editable (1 to 500 characters, blank refused). Save
   also writes the person's placement from step 1, replacing the previous
   one, like "Change the path" on the training plan. Save is
   disabled while saving. The success message adds the count of draft training
   items. Errors are translated, including
   `skill_not_pickable` and `no_manager_key`.

Step 4 also lets you add, edit and remove training items (up to 20). They stay
in the builder, nothing is written, until the final save, which sends them in
`trainingItems`; the API writes them as drafts with the picked skills, the
placement and the agenda item in one transaction. The form is the training
plan's (title, type, optional skill, year, when, cost, team pool, status), with
three differences: the skill is limited to the skills picked in step 3 (a link
to a skill unpicked later is dropped when you return to step 4), and a cost
needs a team pool picked explicitly (no "person's team" default).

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
`currentLevelId`, `targetLevelId`, `targetDate`, `competencyIds` (0 to 4, unique),
`trainingItems` (0 to 20, the fields of a training item without `draft`) and
`agendaText` (1 to 500). `targetDate` is a required key: `YYYY-MM-DD`
or `null` for none (required so an omitted key cannot clear a date set
earlier). Answer 201: `skills`, `trainingItems`,
`oneOnOneId`, `agendaItemId`.

Everything is checked first, then written in one transaction; any refusal
writes nothing, placement included.

- The person's placement (path, current level, target level, target date)
  is upserted, replacing an existing one.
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
