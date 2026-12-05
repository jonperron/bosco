# Tasks module

The Tasks module keeps your own to-do list and calendar. Only the manager who
wrote a task sees it: another manager's task answers 404.

## Enabling

Set `BOSCO_MODULES=...,tasks` (see [modules](modules.en.md)). Routes live under
`/api/modules/tasks/`, for signed-in managers.

## A task

- `title` (1 to 200 characters) and `notes` (0 to 4000 characters);
- `personId`, optional: a person you currently manage;
- `dueDate`, optional; `startTime`, optional (a time needs a date);
  `durationMinutes`, optional, in 15-minute steps (a duration needs a time);
- `done`.

Dates and times are stored as you enter them, with no time zone. Tasks are
stored in plain text in the module schema (not encrypted, like career
objectives).

## Screens

- Home page: a "Today's tasks" card, with the done count and a checkbox per
  task.
- "Tasks" (sidebar link, page `#tasks`): quick add (title, optional date),
  a week calendar (day columns, hour rows, an all-day row), the undated and
  overdue lists, and an edit form.
- A task moves by drag and drop (calendar cell, all-day row, undated list) or,
  from the keyboard, through the edit form.

## API

Under `/api/modules/tasks`: `GET tasks?from=&to=` (dated tasks, both days
included), `GET tasks?undated=true`, `POST tasks`, `PATCH tasks/{id}`,
`DELETE tasks/{id}`.

## Handover and GDPR

- A task linked to a person stays with its author. Once the author no longer
  manages the person, the link shows "former report" (`personName` is null).
- Export: the person's export lists the exporting manager's tasks linked to
  that person.
- Erasing a person deletes every task linked to them; erasing a manager
  deletes their tasks. Free text that names a person is not erased.
- Purge: done tasks older than the module retention, set with
  `MODULE_RETENTION_DAYS=tasks:<days>` (off by default).

Not in v1: recurrence, projects or labels, notifications, Google Calendar,
sharing. The module runs no jobs.
