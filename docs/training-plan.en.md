# Training plan (career module)

The training plan keeps, for each person you manage, their place on a career
path, their assessments, the skills to grow and their training items, plus a
yearly budget pool per team. None of it is encrypted (see
`openwiki/modules/career.md`, section 4). The API lives under
`/api/modules/career/` (see `apps/api/openapi.json`); the screens are in
[Screens](#screens).

Only the person's current manager reads and writes their records (404
otherwise). Team budgets belong to the team's owner only.

## Screens

They show only while the career module runs.

**Person page, "Training plan" button** (next to "1:1s"). The tab has three parts:

- Skills to grow: the person's career path (path, level now, goal level,
  target date, with a form to put them on a path or change it), then the
  skills to grow (competency of the path, level now to target, 1 to 5 dots;
  add/update form, remove).
- "Budget for <year>": for the current year, the totals (allocated, spent,
  planned) of each team pool this person's items are charged to, read only.
  A pool of a team that is not yours says so and shows no totals.
- Planned learning: filter All / Planned / In progress / Done, and a table
  (item, type, skill, when (year), cost, status, actions) with "+ Add",
  Edit, Remove, and "Confirm" for draft items (drafts come from the
  [plan builder](plan-builder.en.md)). Types: Course, Conference, Mentoring, On the job. Type the
  cost as `1200` or `1 200,50`, in the install currency; it is stored in
  cents. "Team pool charged" defaults to the person's team when they are in
  exactly one of your teams.

A locked item (charged to another manager's team after a hand-over, see
Handover) keeps its cost, status and year; a planned one can move to one of
your teams; a spent one cannot be removed, and the error message explains it
(409 `training_charge_locked`).

**Teams.** An opened team shows "Training budget · <year>" with Previous and
Next year, "<name> team pool", the allocated, spent and planned amounts as
three tiles, a warning with the overrun amount when spent plus planned costs
exceed the allocation (none when nothing is allocated or when equal), a source
line, and a form to set the allocated amount. Only the
team's manager sees teams; the API refuses anyone else.

**Person page, "Profile" button** (next to "1:1s" and "Training plan"). The career
section of the person: the levels of their path with the current and goal
levels marked (read only: the placement is still edited on the training plan,
which a button opens), the history (one line per objective done, newest
first, with a button to the Objectives tab) and "Data on this record" (counts of 1:1s, objectives and training
items). There is no core Profile tab yet: the section is its own toggle on the
person's page.

Not on screen yet: assessments and the plan builder screens, the career path
editor.

## Routes

- `people/:personId/placement`: `GET`, `PUT`, `DELETE`. The person's path,
  current level, optional target level and target date.
- `people/:personId/assessments`: `GET`; `PUT`/`DELETE` on
  `/:competencyId`. One assessment per person and competency: a new one
  replaces the previous, there is no history. It holds the self level (as you
  type it), the manager level (1 to 5) and the date.
- `people/:personId/skills`: `GET`; `PUT`/`DELETE` on `/:competencyId`. A
  skill to grow: current level, target level, draft flag.
- `people/:personId/training-items`: `GET`, `POST`; `PUT`/`DELETE` on `/:id`.
  A title, a type (`course`, `conference`, `mentoring`, `on_the_job`), an
  optional competency, a free "when" text, an optional cost, a status
  (`planned`, `in_progress`, `done`), a draft flag and the budget `year`.
- `people/:personId/profile`: `GET`, read only. Counts of the person's 1:1s
  (only those you can read, as in the 1:1s list), objectives (every year) and
  training items (drafts included; counts are exact), and the 50 newest history
  lines of objectives done,
  newest first. Stores nothing; the person's current manager only (404
  otherwise). "Level changed" lines are not served: `career_placement` keeps
  no history.
- `teams/:teamId/budgets/:year`: `GET`, `PUT`. The pool allocated to a team
  for a year, with the totals below.

Amounts are in cents of the install's currency, `BOSCO_CURRENCY` (see
[install](install.en.md)).

## Budget totals

For a team and a year, computed on each read:

- spent: the costs of non-draft items that are `done` or `in_progress`,
  charged to the team for that year;
- planned: the costs of non-draft items that are `planned`.

Drafts count in neither.

## The team pool of a cost

A cost must be charged to one of your teams: without a team pool the API
answers 400 `budget_team_required`. When the request omits the team, the item
keeps its stored team; a new item defaults to the person's only team among
yours, if there is exactly one. A team you name must be your own (404
`team_not_found`). An item without a cost is charged to no team.

## Handover

The records follow the person: the new manager reads and edits them. An
item may stay charged to the previous manager's team pool after a handover.
While the stored team is not one of yours, the item is locked to it: a save
must keep the cost, status, year and draft flag unchanged (clearing the cost
counts as a change), otherwise the API answers 409 `training_charge_locked`;
title, type, skill and timing stay editable. Naming one of your own teams
re-charges the item to it, and every field is free again, but only while the
item is not spent (a draft, or `planned`); an item in progress or done stays
on the team that spent it (409). Deleting a spent item charged to a team that
is not yours is refused (409 `training_charge_locked`); a planned or draft
item can be deleted. The new manager cannot move another team's budget
totals; money spent stays with the team that spent it.

## Deleting what is in use

A career path, level or competency still used by these records cannot be
removed (409): `path_in_use` (people placed on it, assessed or training on
it), `level_in_use` (placed at it or aiming for it), `competency_in_use`
(assessments, skills to grow or training items name it). See
[career paths](career-paths.en.md).

## Error codes

404: `placement_not_found`, `assessment_not_found`, `skill_not_found`,
`training_item_not_found`, `team_not_found`, `person_not_managed`;
400: `budget_team_required`, `invalid_year`; 409: `too_many_training_items`
(500 per person), `training_charge_locked`, `path_in_use`, `level_in_use`,
`competency_in_use`.

## GDPR

The person's export carries `placement`, `assessments`, `skillsToGrow` and
`trainingItems`; erasing the person deletes them. Team budgets are not
personal data: they are neither exported nor erased. The career GDPR
coverage as a whole is in [career](career.en.md) (export and erasure).
