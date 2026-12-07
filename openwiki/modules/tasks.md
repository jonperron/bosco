---
type: specification
title: Tasks module - functional and data specification
description: A manager's own tasks and week calendar. Fields, routes under /api/modules/tasks, handover, GDPR export and erasure, purge hook, web screens, tests.
tags: [module, tasks, calendar, gdpr, specification]
sources:
  - id: tasks-source-lib
    resource: repo://modules/tasks/src/lib.rs
  - id: tasks-source-registry
    resource: repo://crates/bosco-api/src/modules.rs
  - id: tasks-source-tests
    resource: repo://crates/bosco-api/tests/tasks
  - id: tasks-source-web
    resource: repo://apps/web/src/tasks
  - id: tasks-source-e2e
    resource: repo://apps/web/e2e/tasks.spec.ts
  - id: openwiki-source-1dda7485b4cc140fd6a14ff7
    resource: repo://modules/tasks/migrations/0000_tasks.sql
  - id: openwiki-source-fc892e8670e2a40af85df100
    resource: repo://modules/tasks/src/body.rs
  - id: openwiki-source-3bb48740053f2e60edf19283
    resource: repo://modules/tasks/src/gdpr.rs
  - id: openwiki-source-af276c8efad00ecd53e1e49a
    resource: repo://modules/tasks/src/store.rs
generated: { by: "claude-code", at: "2026-12-05T00:00:00.000Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---

# Tasks module

User guide: `docs/tasks.en.md` and `docs/tasks.fr.md`. Enabled with
`BOSCO_MODULES=...,tasks`.

## Rules

- Only the author sees a task; another manager's task answers 404.
- Fields: `title` (1-200), `notes` (0-4000), optional `personId` (a person the
  author currently manages), optional `dueDate`, optional `startTime` plus
  `durationMinutes` (15-minute steps); a time needs a date, a duration needs a
  time; `done`. Dates and times are stored as entered, no time zone.
- Plaintext storage in the module schema (not encrypted, like career
  objectives).
- Routes under `/api/modules/tasks`: `GET tasks?from&to` (both days included)
  or `GET tasks?undated=true`, `POST tasks`, `PATCH tasks/{id}`,
  `DELETE tasks/{id}`.
- Handover: a task linked to a person stays with its author; once the author no
  longer manages the person, the link shows "former report" (`personName`
  null).
- No jobs. Not in v1: recurrence, projects or labels, notifications, Google
  Calendar, sharing.

## GDPR and purge

- Export: the exporting manager's tasks linked to the person.
- Erasing a person deletes every task linked to them; erasing a manager deletes
  their tasks. Free text naming a person is not erased.
- Purge hook: done tasks older than the retention
  (`MODULE_RETENTION_DAYS=tasks:<days>`, default off).

## Web (`apps/web/src/tasks/`)

- "Today's tasks" card on the home page (done count, checkboxes).
- Tasks screen (sidebar link, section `#tasks`): quick add, week calendar (day
  columns, hour rows, all-day row), undated and overdue lists, edit form.
- Drag and drop between calendar cell, all-day row and undated list; the edit
  form is the keyboard path.

## Tests

`crates/bosco-api/tests/tasks/` (routes, rights, GDPR, purge, real Postgres).
The web e2e is `apps/web/e2e/tasks.spec.ts`. See [modules](../architecture/modules.md).
