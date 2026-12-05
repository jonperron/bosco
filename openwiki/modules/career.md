---
type: specification
title: Career module (Carrière) - functional and data specification
description: The first business module, Career - 1:1s, objectives, training plan, shared career paths, plan builder and team training budget. Screens, data model, encryption choices, rules, deviations from the UI design and delivery slices after lot 7.
tags: [module, career, one-on-one, objectives, training, specification]
sources:
  - id: career-source-manager-keys
    resource: repo://apps/api/src/crypto/manager-keys.service.ts
  - id: career-source-one-on-one-rights
    resource: repo://apps/api/src/rights/one-on-one.ts
  - id: openwiki-source-5cae2828e1450cea4316aeb1
    resource: repo://crates/bosco-api/src/modules.rs
  - id: openwiki-source-527c4a453d1f181ccd8010c5
    resource: repo://modules/career/src/lib.rs
generated: { by: "claude-code", at: "2026-11-30T00:00:00.000Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-05T12:51:12.137Z
---

# Career module (Carrière)

Status: specification. Slice 1 (1:1s) has its backend (API) implemented in
`modules/career` and its web screen (the 1:1s toggle of "My people", shown when `GET /api/modules`
lists `career`). Slice 2 (objectives) has its backend (API) and its web screen (the Objectives button of
"My people", shown when `GET /api/modules` lists `career`) implemented. Slice 3 (shared career paths, API only, no UI) is implemented, see
`docs/career-paths.en.md`. Slice 4 (training plan and team budgets, API and web screens) is
implemented, see `docs/training-plan.en.md`. Slice 5 (plan builder, API and web screens) is implemented, see
`docs/plan-builder.en.md`. Slice 6 (profile career section: read-only
`GET people/{personId}/profile` and the web section) is implemented, see
`docs/training-plan.en.md`. Every other slice is not started. Source: the UI
design drawn by the
user (screens People > 1:1s, Objectives, Training plan, Profile; Career &
training > Paths, Plan builder) and the decisions of 2026-11-30 below. Every
slice starts after lot 7 (module framework) is merged.

Rust port (lot R5): the 1:1s, the profile and the objectives (step 4a), the career paths
and the module's full GDPR export and erase (step 4b), then growth, the training plan and
the plan builder (step 4b part 2) are ported to the crate `bosco-module-career`, and
step 4c registers the crate in `bosco-api`, so Rust serves career; see
[the module framework](../architecture/modules.md#career-in-rust-first-part-lot-r5-step-4a),
[its second part](../architecture/modules.md#career-in-rust-second-part-lot-r5-step-4b)
and [its third part](../architecture/modules.md#career-in-rust-third-part-lot-r5-step-4b-part-2).

## 1. Purpose and scope

The Career module gathers what a manager keeps today in Google Docs (1:1
notes, objectives, growth plans) and in Lucca (training requests and budget)
into one place, next to the people records of the core:

- 1:1s: agenda, private notes, a shared summary, action items, history.
- Objectives per person and year, with key results and progress.
- Career paths shared by the install: levels, competencies, expected levels.
- Per person: assessed levels, skills to grow, a training plan.
- A training budget per team and year.

It is a manager's working tool, not an HR system: no review workflow, no
approval queue, no ranking.

Settled decisions (2026-11-30):

- **Career paths are shared by the whole install** (one organisation per
  install) and filled in inside the tool. Any manager can create and edit
  paths, levels, competencies and the expected-level matrix; there is no
  import in v1. With no admin in v0, edits are open to every manager, and
  each path, level, competency and matrix cell records who last changed it
  and when (traceability principle).
- **The 1:1 shared summary is kept**, as a field separate from private notes,
  encrypted with the manager key like the notes. Nobody else reads it in v0
  (managed people never log in); it exists to be copied or sent to the person
  and for the GDPR export.
- **A team training budget is in v1**: one pool per team and year, the
  allocated amount set by the team's manager. Training items carry a cost;
  spent = sum of costs of Done and In progress items, planned = sum of costs
  of Planned items. No approval queue (there is no requester user). Amounts
  are shown per team, never as a ranking of individuals.

## 2. Screens

The person screens are tabs on the core person page (header: name, job
title, team, "reports to you since", "No account - record kept by you",
"Start 1:1"). The Career & training screens live under the module's own
navigation entry.

### 2.1 Person > 1:1s

- The current or next 1:1 (date, time), marked "Encrypted - only you".
- Agenda: an ordered list of items; the manager adds, reorders, removes.
  Items saved from the plan builder appear here.
- Private notes and Shared summary: two separate text fields.
- Action items: add, tick done.
- Save.
- Side panel: the person's objectives for the current year with progress,
  and the list of past 1:1s (date, number of action items); opening one shows
  it read-only.
- "Start 1:1" creates a 1:1 for now if none is scheduled.

### 2.2 Person > Objectives

- Year switcher (current year and earlier years), summary "n of m done".
- One card per objective: title, due date and set date, status pill (On
  track, At risk, Done, Carried over), progress bar 0-100, key results,
  "updated <date> in a 1:1", number of linked 1:1s, Edit.
- "+ Add objective".
- Note on the page: "Progress is never rolled up into team metrics."

### 2.3 Person > Training plan

- Skills to grow, towards the target level of the person's path: competency,
  current level -> target (1-5 dots), link "Edit in plan builder".
- Budget for the year: the pool of the team the item is charged to, with
  allocated, spent, planned. Team-level totals only.
- Planned learning: filter chips All / Planned / In progress / Done, a table
  (item, type, skill, when, cost, status), "+ Add". Draft items saved from
  the plan builder show a draft marker until the manager confirms them.

### 2.4 Person > Profile (career section)

The core owns the rest of the profile (role, team, manager, dates, GDPR
actions). The module adds:

- Career path of the person: the levels of their path, current level and
  goal level, with links to the training plan and objectives.
- History lines contributed by the module (objective done, level changed).
- Counts in "Data on this record": 1:1 notes (encrypted), objectives,
  training items; the core's GDPR export and delete cover them (lot 8).

### 2.5 Career & training > Paths

- List of paths (name, number of levels, number of people on it).
- For the selected path, the matrix: competencies as rows (name, short
  hint), levels as columns, each cell an expected level 1 (learning) to 5
  (sets the standard) with a written description and examples. Click a cell
  to edit it.
- "+ New path", "+ Competency", add, rename, reorder or remove levels.
- "Last edited by <manager> on <date>" for the path and per cell.
- "Build a plan from this path" opens the plan builder.

### 2.6 Career & training > Plan builder

A four-step flow for one person:

1. Person and target: a person the manager currently manages, path, current
   level, target level, target date. Nothing is written yet: the target stays
   in the builder.
2. Gap analysis: per competency of the path, the self level, the manager
   level, the expected level at the target, and the gap
   `target - min(self, manager)` ("At level", "+1 level", "+n levels").
   Rows where self and manager differ by one level or more are highlighted
   ("talk it through before you pick"). A row with no assessment, or no
   expected level at the target, has no gap and cannot be picked: assess it
   first.
3. Pick skills to grow: up to 4, only among rows with a positive gap.
4. Agree in a 1:1: save. Saving writes the person's placement (path, current
   level, target level, target date; replaces an existing one), the picked skills (now -> target) and
   any training items added in this flow to the person's training plan as
   drafts, and adds one agenda item to the person's next 1:1 (created if
   none is scheduled). The next 1:1 is the manager's earliest active 1:1 with
   the person scheduled from the start of today; else a new one is created.

Implementation notes (web): Next on step 1 saves nothing; step 2 reads the gap
with `GET .../plan-builder/gap` using the step 1 values as query params. The
save `POST .../plan-builder` takes `pathId`, `currentLevelId`, `targetLevelId`
and `targetDate` (key required, value `null` for none, strict `YYYY-MM-DD`) and
upserts the placement in the same transaction as the draft skills, training
items and encrypted agenda item; a refused save (409, 404, 400) writes nothing,
placement included. Step 2's "Assess" still saves each assessment at once. Step 4 adds, edits and
removes training items (up to 20) in the builder state; nothing is written
until the final save, which sends them in `trainingItems`. The item form is the
training plan tab's, except that the skill is limited to the skills picked in
step 3 (a link to a skill unpicked later is dropped when returning to step 4)
and a cost needs a team pool picked explicitly (no "person's team" default).
The success message adds the count of draft items. Step 2 offers "Assess" per row.

## 3. Data model

All tables live in the module's own Postgres schema. References to core
records (`person_id`, `manager_id`, `team_id`, `edited_by`) are plain UUIDs
with no foreign key into `core`: the module never reads core tables, it
resolves and checks them through the core contract API (lot 7). Every table
has `id`, `created_at`, `updated_at`.

| Entity | Fields |
| --- | --- |
| `one_on_one` | `person_id`, `manager_id` (author), `scheduled_at`, `private_notes` (enc), `shared_summary` (enc), `archived_at` (null while active) |
| `one_on_one_agenda_item` | `one_on_one_id`, `position`, `text` (enc), `source` (manual or plan builder) |
| `one_on_one_action_item` | `one_on_one_id`, `text` (enc), `done_at` |
| `objective` | `person_id`, `year`, `title`, `due_on`, `status` (`on_track`, `at_risk`, `done`, `carried_over`), `progress` (0-100), `set_on`, `closed_on` |
| `objective_key_result` | `objective_id`, `position`, `text` |
| `objective_one_on_one` | `objective_id`, `one_on_one_id` (the 1:1s where it was discussed or updated); a link needs an active 1:1 of the caller, with the same person, written during the current attachment, else `one_on_one_not_linkable`; migration `0003_objectives` |
| `career_path` | `name`, `edited_by`, `edited_at` |
| `career_level` | `path_id`, `position`, `name`, `edited_by`, `edited_at` |
| `career_competency` | `path_id`, `position`, `name`, `hint`, `edited_by`, `edited_at` |
| `career_expectation` | `level_id`, `competency_id`, `expected_level` (1-5), `description`, `edited_by`, `edited_at`; unique (`level_id`, `competency_id`) |
| `career_placement` | `person_id`, `path_id`, `current_level_id`, `target_level_id`, `target_date` |
| `assessment` | `person_id`, `competency_id`, `self_level` (1-5, as typed by the manager), `manager_level` (1-5), `assessed_on` |
| `skill_to_grow` | `person_id`, `competency_id`, `now_level`, `target_level`, `draft` |
| `training_item` | `person_id`, `title`, `type` (`course`, `conference`, `mentoring`, `on_the_job`), `competency_id` (skill, optional), `when_text`, `cost_cents` (null = no cost), `budget_team_id`, `status` (`planned`, `in_progress`, `done`), `draft` |
| `team_budget` | `team_id`, `year`, `allocated_cents`; unique (`team_id`, `year`). Amounts use the install's one currency, `BOSCO_CURRENCY` in `.env` (decided 2026-11-30) |

Notes:

- `self_level` is what the person said, typed by the manager; the person
  never enters it (no account).
- Spent and planned are computed, never stored: spent = sum of `cost_cents`
  of non-draft items with status `done` or `in_progress` and
  `budget_team_id` = the team, for the year; planned = the same for
  `planned`. `budget_team_id` is required when `cost_cents` is set; it
  defaults to the person's team when the person is in exactly one of the
  manager's teams. An item charged to a team that is not the caller's is
  locked: money spent stays on the team that spent it (409
  `training_charge_locked`), a plan can be re-charged or deleted.
- Deleting a level or competency that assessments, skills or training items
  reference is refused while references exist (the editor shows where).

### Encryption

Encrypted fields (marked "enc") go through the lot 7 manager-key API,
`encryptFor(managerPersonId, plaintext, purpose)` /
`decryptFor(managerPersonId, ciphertext, purpose)`, keyed to the 1:1's
author, with a purpose naming the field and its row (for example
`one_on_one.private_notes:<id>`) so a ciphertext cannot be moved to another
field or row.

| Field | Encrypted | Why |
| --- | --- | --- |
| 1:1 private notes | Yes | The most sensitive data in Bosco; principle "private notes are encrypted, one key per manager". |
| 1:1 shared summary | Yes | Settled decision; written in the same sitting as the notes and often as personal. |
| Agenda items, action items | Yes | Part of the 1:1 record and archived with it; they routinely name health, conflicts or pay topics. |
| Objective title, key results | No | Working records that follow the person (see Rules) and that the current manager must read after a manager change; encrypting them with one manager's key would lock them to that manager. Not confidential notes. |
| Training item title, `when_text` | No | Same as objectives; the budget totals need the costs in clear. |
| Career path, level, competency names, expectation descriptions | No | Shared by every manager of the install; there is no single owner key, and they describe roles, not people. |
| Numeric levels, statuses, progress, costs, dates | No | Not free text; needed for gap analysis and budget sums. |

## 4. Rules

- **Isolation**: the module has its own Postgres schema and its own role with
  rights on that schema only; the database refuses any read of `core` by the
  module, and a test proves it (lot 7). People, teams, management
  attachments and the sharing flag come only from the core contract API.
- **Activation**: the module runs only when listed in `BOSCO_MODULES`. When
  removed, its schema and data are kept and its routes return 404;
  re-adding it restores everything (lot 7).
- **Scope**: a manager sees and edits career data only for people they
  currently manage; anyone else is a 404, as in the core person routes.
  Team budgets are visible and editable only by the team's manager. The
  plan builder's person list holds only currently managed people.
- **Career paths**: readable and editable by every manager of the install;
  each change records `edited_by` and `edited_at`.
- **Manager change**: when a person's manager changes, their 1:1s (with
  agenda and action items) are archived (`archived_at` set), not transferred.
  The author always reads their own archived 1:1s. The current manager reads
  previous managers' archived 1:1s only when `ONE_ON_ONE_SHARING` is on, as
  decided by the core (`oneOnOne.canRead`, which `oneOnOne.decrypt`
  applies too); decryption then uses the author's key and rejects with
  `NotDecryptableError` when the data does not open (409
  `one_on_one_unreadable`). Lists are filtered with `oneOnOne.canRead`.
  Read-only is derived from the core attachment, not from `archived_at`
  alone; the `person.handed-over` event stamps `archived_at`. Everything else moves with the person to the
  new manager: objectives, placement, assessments, skills to grow and
  training items (decided 2026-11-30).
- **No ranking**: nothing ranks or compares individuals. Objective progress
  never rolls into team metrics. The budget shows team totals; there is no
  per-person spend league.
- **GDPR**: the core's export and delete (lot 8) cover every row of the
  module for a person (1:1s decrypted for the export, objectives of all years in plaintext under the
  key `objectives`,
  assessments, skills, training items, placement) and, for a manager, their
  `edited_by` traces. Done (slice 1 erase hook): erasing a person deletes
  the 1:1s about them (agenda and action items by cascade), and sets `edited_by` to NULL on the paths, levels,
  competencies and cells they edited last (migration 0003 makes the column
  nullable; `editedBy` is nullable in the API). The paths stay. The 1:1s the
  manager wrote about others are not deleted: the module's `gdprNoteHandover`
  hook re-encrypts each one (every field, agenda and action item) for the
  current manager of the person it is about, who becomes its author, and it
  stays archived; the new owner reads it as their own, whatever
  `ONE_ON_ONE_SHARING` says. Erasure answers 409 `notes_subject_unmanaged`
  while a person those notes are about has no current manager, and 409
  `notes_owner_no_key` while that manager has no key (they create it, then the
  erasure is retried). A field that no longer opens is dropped (private notes or
  shared summary cleared, agenda or action item deleted) with a `discard` audit row. Accepted limits: free
  text naming a person is not erased; a write by the erasing manager during
  an erasure can survive it. Anyone who still manages someone cannot be
  erased (409 `still_manages`), whoever asks.
- **Writes** follow the core conventions: validated DTOs, the per-account
  write limit (429), stable untranslated error codes.

## 5. Out of scope and deviations from the design

| In the design | Decision | Reason |
| --- | --- | --- |
| "Invite Léa", "What Léa can see", per-person sharing toggles, "visible to Léa if sharing is on", "Sharing settings" | Dropped | Managed people never log in; there is nothing to share with. |
| "Self-review from Léa" in the mid-year checklist | Dropped | No self-service; the manager types the self level in the assessment. |
| Admin navigation entry, "Rules set in Admin > GDPR" | Dropped | No admin in v0; GDPR retention rules come from lot 8 and the install `.env`. |
| Budget "Waiting approval" status, Approve / Decline, "1 request waiting" | Dropped | No requester user, so no approval queue; Planned replaces Pending. |
| Training type "Workshop" (catalog sample) | Not a type | The table uses Course, Conference, Mentoring, On the job. |
| Suggested learning from a learning catalog | Deferred | No catalog exists; needs its own data source. |
| "Import framework" | Deferred | Paths are filled in inside the tool in v1. |
| Mid-year review card and checklist | Deferred | Review workflow is beyond v1; objectives are its input when it comes. |
| Top nav entries Today, Team metrics, Tasks, Surveys, Projects | Not this module | Other modules or core screens. |
| `training_item` has no budget year | Added a `year` column (budget year) | Per-year team totals need it; the spec had none. |
| Assessment history | One assessment per person and competency; the latest replaces the previous, no history | Slice 4 keeps it simple; a history can come with the plan builder. |
| A new manager must own the item's team pool | After a handover a new manager may keep an item's stored team pool, but the item is locked to it (user decision 2026-12-01) | The records follow the person, yet the new manager must not move another team's budget totals. While the stored team is not the caller's, PUT keeps `cost_cents`, `status`, `year` and `draft` unchanged (else 409 `training_charge_locked`); naming one of the caller's teams re-charges a draft or `planned` item, a spent one stays (409); DELETE of a spent item is refused (409), a planned or draft one is allowed. |
| Year switcher with any year | Five years: this year and the four before | Keeps the control small; `GET objectives?year=` itself accepts 2000-2100. |
| Delete an objective | Not offered | The API has no route for it. |
| Edit a key result's text | Not offered in the UI | `PATCH` exists; the screen only adds and removes key results. |
| History lines "level changed" in the profile | Not served; only "objective done" lines exist | `career_placement` keeps no history; it would need a new table and migration. |
| Core Profile tab hosting the career section | The section is its own toggle ("Profile") on the person row | The web app has no core Profile tab yet. |
| Plan builder save is atomic and not idempotent | A second save upserts the same skills, adds the items and an agenda item again; two saves racing with no 1:1 can each create one | Documented shortcut; the web screen disables submit while saving. |
| Plan builder writes the placement only at the final save | The save body carries `targetDate` (required key, nullable value) and upserts the placement in its transaction; step 1 and step 2 write nothing about it (user decision 2026-12-02) | The manager can abandon the builder without changing the person's path; a required key means an omitted `targetDate` cannot clear a date set earlier. |
| Every training item is charged to a team | An item without a cost is charged to no team | Only costs need a pool (400 `budget_team_required` otherwise). |

## 6. Delivery slices

One PR each, in order, all after lot 7 merges. Each slice ships API routes
(OpenAPI, typed client), web screens with fr and en i18n, and integration
tests against a real Postgres, including rights-matrix rows (current
manager, previous manager, other manager, unauthenticated) for every new
route.

1. **Module skeleton and 1:1s**: schema and role, `BOSCO_MODULES`
   registration, 1:1 create/edit with encrypted notes, summary, agenda and
   action items, past 1:1s, archive on manager change with
   `ONE_ON_ONE_SHARING` reads.
2. **Objectives**: per year, key results, status, progress, links to 1:1s.
3. **Shared career paths and the competency matrix editor**, with
   `edited_by` / `edited_at`.
4. **Training plan and team budget**: training items, skills to grow,
   placement, assessments, the team pool and its computed totals.
5. **Plan builder**: gap analysis, pick up to 4 skills, save as draft to the
   training plan and to the next 1:1's agenda.
6. **Profile tab career section**: path, goal, history lines, data counts.

## Unresolved points

- Settled: erasure is refused with 409 `notes_subject_unmanaged` until that
  person is attached to a manager or erased. Settled (1 Dec 2026): the new
  owner reads handed-over 1:1s as their own, whatever `ONE_ON_ONE_SHARING` says.
