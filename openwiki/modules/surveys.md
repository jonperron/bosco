---
type: specification
title: Surveys module - functional and data specification
description: Anonymous team surveys answered through a tokenized link Bosco mails. Data model, manager routes under /api/modules/surveys, public routes under /api/public/modules/surveys, mail jobs, reminders, anonymity, GDPR, purge, tests.
tags: [module, surveys, public-routes, mail, jobs, gdpr, specification]
sources:
  - id: surveys-source-lib
    resource: repo://modules/surveys/src/lib.rs
  - id: surveys-source-routes
    resource: repo://modules/surveys/src/routes.rs
  - id: surveys-source-public
    resource: repo://modules/surveys/src/public.rs
  - id: surveys-source-jobs
    resource: repo://modules/surveys/src/jobs.rs
  - id: surveys-source-migration
    resource: repo://modules/surveys/migrations/0000_surveys.sql
  - id: surveys-source-tests
    resource: repo://crates/bosco-api/tests/surveys
  - id: openwiki-source-6b3a90ff29f39a048da1dfc0
    resource: repo://modules/surveys/src/gdpr.rs
  - id: openwiki-source-459a3778d3ea38f66993388c
    resource: repo://modules/surveys/src/model.rs
  - id: openwiki-source-22eb4f2664890e88f7a223ef
    resource: repo://modules/surveys/src/results.rs
  - id: openwiki-source-1537944d4cc6014462d32bfe
    resource: repo://modules/surveys/src/store.rs
generated: { by: "claude-code", at: "2026-12-05T00:00:00.000Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---

# Surveys module

`modules/surveys` (`bosco-module-surveys`), enabled with
`BOSCO_MODULES=...,surveys`. It declares `people:read`, `jobs`, `mail` and
`public`, so the server refuses to start with it enabled unless `SMTP_URL` and
`SMTP_FROM` are set.

## Rules

- A survey: `title` (1-200, one line), `language` (`fr` or `en`: the mail and
  the answer page), 1 to 20 questions, optional `closesOn` (last day answers
  are taken, included). A question is `scale` (1-5), `choice` (2 to 6
  options, one answer) or `text` (up to 2000 characters); any answer may be
  left out (null), and a blank text answer is stored as left out. A NUL
  character is refused in prompts, options and text answers.
- States: `draft` -> `open` -> `closed`. Closed by hand (`close`) or once
  `closesOn` has passed (computed on every read, no job). Only a draft
  changes (`PUT`, the whole draft, recipients included); questions are frozen
  once open. Delete works in any state and takes the answers with it.
- Opening needs at least 3 recipients, else 422 `too_few_recipients`; at most 100,
  else 422 `too_many_recipients` on create and replace (the core caps mail at 100 per
  manager per hour; lifted once the job runner retries rate-limited mail jobs).
- Recipients: people the author manages now, checked under the core's
  people lock on create, replace and open (404 `person_not_managed`).
- Only the author sees a survey; another manager's answers 404
  `survey_not_found`, like a missing one.

## Routes

Manager (`/api/modules/surveys`, session): `GET` and `POST surveys`, `GET`,
`PUT` and `DELETE surveys/{id}`, `POST surveys/{id}/open`,
`surveys/{id}/close`, `surveys/{id}/reminders`. A survey reads with its
counts (`recipients`, `sent`, `answered`, `missing`), `canRemind`, the person
ids asked, and `results` (null while the survey is open, and below 5 answers once closed).

Public (`/api/public/modules/surveys`, no session, the core's per-IP write
limit and origin check): `POST form` (`{token}`: title, language, questions,
closing day) and `POST answers` (`{token, answers}`, 204). The token is never
in a path or query string. Unknown, malformed, used and closed tokens, and a
body without a token, get the same 404; a wrong answer gets 400 and spends
nothing.

## Links, mail and reminders

- Opening queues one `send` job per recipient (`enqueue_in`, so no second lock wait), inside the opening
  transaction; a job takes the survey row first (`for share`, before its
  recipient row, as every route; 5 s lock and 10 s statement bounds), so one
  taken early waits for the commit, then
  sees it open. Job data holds ids only (`surveyId`, `recipientId`,
  `personId`, so a person's erasure drops their pending job).
- A job generates a fresh `PublicToken`, stores its hash on the recipient
  row, mails `<public url>/s#<token>` through `CoreContract::send_mail`, and
  commits only once the mail left; a retry finds the row marked and sends
  nothing. A person no longer managed (`send_mail` answers false) gets
  nothing and keeps their stored link.
- Only the hash is stored, so a reminder carries a new token and the older
  link stops working; the newest mail always works.
- The link's address is `CoreContract::public_url()` (`PUBLIC_URL` in Google
  mode, the loopback address in local mode), never the request's `Origin`:
  no `origin_required` error, no origin stored.
- A reminder that overtakes a first mail still pending is worded as the
  first mail.
- A public answer or a deletion that waits on a held survey row answers 503
  `survey_busy` with `Retry-After`, instead of hanging.
- "Send a reminder" (`POST reminders`) queues a `remind` job for EVERY
  recipient, answered or not, so the per-person mail audit row does not reveal
  who answered; the mail says to ignore it if already answered, and an answered
  recipient's link 404s (no second answer). At most once per 24 hours per
  survey (429 `reminder_too_soon` with `Retry-After`). No automatic reminder.
  A 100-person survey's reminder uses the manager's whole hourly mail budget.

## Anonymity

The `answer` table has `id`, `survey_id` and `answers` only: no recipient
id, no timestamp. Answering spends the token (`answered_at` set, hash
cleared) and inserts the answer in one transaction, the recipient row locked
so two concurrent answers cannot both pass. Results (per question: counts per
value or option, the mean for a scale, non-empty texts) read the answers in
random order and show only once the survey is closed (manual close or
closing day passed) and has 5 answers or more, and per question only from 5
given answers (a question most people left out shows nothing). Live results would let a
manager refreshing between answers work out one answer, so open surveys
show counts only; the mail's privacy sentence says totals come after close. The app has
no way to link an answer to a person; a database reader still can, since
the answer and its recipient row are written by one transaction.

## GDPR and purge

- Export: every survey the person was asked (`surveyId`, `title`, `sentAt`),
  whoever wrote it; never the answers, nor whether they answered.
- Erasing a person deletes their recipient rows; their anonymous answers
  stay. Erasing a manager deletes their surveys, recipients and answers.
- Purge (`MODULE_RETENTION_DAYS`): surveys closed before the cutoff, by hand
  or by their closing day; drafts and open surveys stay.

## Tests

`crates/bosco-api/tests/surveys/` on a throwaway compose database, with the
real job runner and an in-process SMTP sink: the full flow (draft, open,
mails, form, answers, threshold, close), a final answer and concurrent
double answer, reminders (every recipient, answered link 404s, new link, 24 h), recipient cap, opening
checks, a handed-over person's link, the rights rows (author / other manager
/ anonymous; unknown, malformed, used, closed tokens), GDPR export and
erasure, purge.

## Web (`apps/web/src/surveys`)

- `#surveys` (sidebar entry only when `BOSCO_MODULES` has `surveys`): list,
  draft form (title, language, optional last day, 1-20 questions, recipients
  one by one or a team's members; the picker says 3 to 100 and refuses to save
  above 100), open (3+ recipients, else the refusal is shown), close, delete,
  detail with counts (links sent, answered, missing) and, once the survey is
  closed with 5+ answers, results (per question from 5 answers to it); while
  open it shows "Results appear once the survey is closed, with 5 answers
  minimum.", and "Send a reminder to all recipients" (a new link to every
  recipient, answered or not; the screen says when the next one is possible).
- Answer page `/s#<token>`, outside the app and with no sign-in: the token is
  read from the fragment, removed from the address bar at once and sent only
  in POST bodies; the page speaks the survey's language; every unknown, used,
  expired or closed link shows the same "this link does not work" page. The
  browser's global history still keeps the first-opened link. It also tells
  respondents the manager sees only totals, and only once the survey is closed
  with at least 5 answers.
- The silent Google re-sign-in never runs on `/s` and never stores a link
  token as the return section. The e2e local server enables surveys with
  `SMTP_URL` to a loopback sink (`E2E_SMTP_PORT`, default 2525).
