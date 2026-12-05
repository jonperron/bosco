# Career module

The Career module keeps your 1:1s with the people you manage. Slice 1 covers the
1:1s, through the API and the "My people" screen. Slice 2 (objectives) has its API and
the "Objectives" screen of "My people".

## Enabling

Set `BOSCO_MODULES=career` (see [modules](modules.en.md)). Routes live under
`/api/modules/career/`, for signed-in managers. The install needs a master
key, and each manager needs their own key, because notes are encrypted.

## The 1:1s screen

With the module enabled, each person's page (open it from "My people") has a "1:1s" toggle (no
toggle when the module is disabled; the screen reads the enabled modules from
`GET /api/modules`). It shows:

- "Start 1:1", which creates a 1:1 when none is scheduled from today on;
- the current 1:1: agenda (add, move up or down, remove), private notes and
  shared summary (saved with Save), and action items (add, tick);
- past 1:1s, opened read-only. Archived 1:1s of a previous manager appear
  only when the API returns them (1:1 sharing, see Handover).

API error codes are shown as translated messages. Encryption needs the master
key and your own key (Encryption key panel, Settings page).

## The Objectives screen

With the module enabled, each person's page also has an "Objectives"
button, which opens the region "Objectives of <name>":

- a year switcher (this year and the four before) and "n of m done" for the
  year shown;
- the note "Progress is never rolled up into team metrics.";
- one card per objective: title, status pill (On track, At risk, Done,
  Carried over), due date or "No due date", set date, progress bar, and key
  results (add, remove);
- "Discussed in n 1:1s": the linked 1:1s by date, each with an Unlink button
  (a 1:1 you cannot open shows as "A 1:1 you cannot open"), and a picker to link
  one of the person's active 1:1s (not archived, written by you during your
  current attachment);
- an Edit form (title, due date, status, progress 0-100) and "+ Add
  objective" for the year shown.

Not offered: deleting an objective (the API has no route for it), editing a
key result's text (the API allows it, the screen does not use it yet) and
years older than four years back. The errors `objective_not_found` and
`one_on_one_not_linkable` are shown as translated messages.

## The Today view

With the module enabled, the Today page (home, no hash) shows two cards. "Upcoming 1:1s"
lists the 1:1s from today on (when none is in the future, it becomes "Last
1:1s", oldest first). "Needs your attention" lists the people you have had no
1:1 with for 4 weeks or more, or never; 1:1s of a previous manager do not
count.

## What it stores

Per 1:1 with a person: private notes, a shared summary, an agenda and action
items. Each field of each row is encrypted with the author's key, under its
own purpose, so a stored value cannot be swapped for another.

Routes: `GET`/`POST people/:personId/one-on-ones`, `GET`/`PATCH
one-on-ones/:id`, agenda (`POST one-on-ones/:id/agenda`, `PUT .../agenda/order`,
`DELETE .../agenda/:itemId`) and action items (`POST .../action-items`,
`PATCH .../action-items/:itemId`). The generated reference is
`apps/api/openapi.json`.

Per person and year, objectives: title, due date, status (`on_track`,
`at_risk`, `done`, `carried_over`), progress and up to 20 ordered key results.
They are not encrypted and follow the person when the manager changes; only
the current manager reaches them (404 otherwise). `closed_on` is set when the
status becomes `done` or `carried_over`, kept while it stays closed, and
cleared otherwise. An objective can be linked to a 1:1 only if that 1:1 is
active, yours, with the same person and written during your current
attachment to them. An archived 1:1, one of another person or one from an
earlier tenure is refused with `one_on_one_not_linkable`; unlinking also works
on an archived 1:1. The tables come from migration `0003_objectives`.

Routes: `GET people/:personId/objectives?year=` (year required, 2000-2100),
`POST people/:personId/objectives`, `PATCH objectives/:id`, key results
(`POST objectives/:id/key-results`, `PATCH`/`DELETE .../key-results/:resultId`)
and links (`PUT`/`DELETE objectives/:id/one-on-ones/:oneOnOneId`).

## Handover

When a person is handed over, the previous manager's 1:1s are archived and
become read-only. Their author keeps reading them. The successor reads them
only if 1:1 sharing is on for that person; the audit log then names the
successor as the reader. The list shows only the 1:1s the core would let
you open (`one_on_one_can_read`).

A 1:1 is read-only when its author is not the person's current manager, or
it predates their current attachment. The module derives this from the core
on each read; the `person.handed-over` event only stamps `archived_at`.

## GDPR export

The export of a person includes the 1:1s the exporting manager can open,
decrypted. The others are left out. It also lists the person's objectives,
all years, in plaintext, under the key `objectives`, and carries the person's
`placement`, `assessments`, `skillsToGrow` and `trainingItems` (see
[training plan](training-plan.en.md)), next to the 1:1s and the career path
edit traces.

## GDPR erasure

When a person is erased (`DELETE /api/people/:id`), the module deletes their
objectives (with key results and links), the 1:1s about them, with their
agenda and action items, and their placement, assessments, skills to grow and
training items. Team budgets are not personal data and stay. The 1:1s they
wrote as a manager are not deleted: see below. Career paths stay: the paths, levels, competencies and cells
they last edited get `edited_by` set to null. A manager who still manages
someone cannot be erased (409 `still_manages`): hand over first.

The 1:1s an erased manager wrote about other people are kept. Before any
module deletes anything, the core re-encrypts each one (every field, agenda
and action items) for the current manager of the person it is about. That
manager becomes the note's author and it stays archived (read-only); they
read it as their own note, whatever `ONE_ON_ONE_SHARING` says. Every field
re-encrypted writes a `reencrypt` row in the audit log. The erasure is
refused, before anything is deleted, with 409 `notes_subject_unmanaged` when
a person those notes are about has no current manager (attach them to a
manager, or erase them, first), and 409 `notes_owner_no_key` when that
manager has no encryption key yet (they create it, then the erasure is
retried). The erased
manager's key is deleted only once every note has moved. If a failure
happens after some notes moved, they stay moved and the person is not
erased; a retry completes.

A field that no longer opens (tampered, or sealed under another purpose) is
dropped instead of blocking the erasure: private notes or shared summary are
cleared, an agenda item or action item is deleted. The audit log gets a
`discard` row with no content. Any other crypto failure (a broken master or
manager key, or a field in a format version this release does not read) fails the erasure with 503 and drops nothing.

Accepted limits: a write by the erasing manager during an erasure can
survive it, and free text that names a person (in another person's notes,
for example) is not erased.

## Error codes

Stable, untranslated codes in the response body `code`:

- `person_not_managed`, `one_on_one_not_found`, `item_not_found`,
  `objective_not_found` (404);
- `one_on_one_read_only` (archived, or not yours), `agenda_changed` (the
  order must list every item once), `too_many_items`, `one_on_one_not_linkable`,
  `no_manager_key`, `one_on_one_unreadable` (stored data that does not open: moved or
  tampered) (409);
- `encryption_not_configured` (501).
