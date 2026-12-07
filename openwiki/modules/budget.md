---
type: specification
title: Budget module - functional and data specification
description: Yearly budget per owned team. Allocations, open positions, licences, expenses, overview rules, routes under /api/modules/budget, validation, GDPR, handover.
tags: [module, budget, gdpr, specification]
sources:
  - id: budget-source-lib
    resource: repo://modules/budget/src/lib.rs
  - id: budget-source-routes
    resource: repo://modules/budget/src/routes.rs
  - id: budget-source-registry
    resource: repo://crates/bosco-api/src/modules.rs
  - id: budget-source-tests
    resource: repo://crates/bosco-api/tests/budget
  - id: openwiki-source-8b70b94edbd3de33f0a1cee6
    resource: repo://modules/budget/migrations/0000_budget.sql
  - id: openwiki-source-03a8ad74ab42c3f4a6e837c7
    resource: repo://modules/budget/src/common.rs
  - id: openwiki-source-44294a394cd737426e32a184
    resource: repo://modules/budget/src/gdpr.rs
  - id: openwiki-source-a67c72ad5a57d4d96def41f9
    resource: repo://modules/budget/src/licences.rs
  - id: openwiki-source-fe256c6d7fe731bc98376e05
    resource: repo://modules/budget/src/positions.rs
generated: { by: "claude-code", at: "2026-12-07T19:16:14.203Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-07T19:16:14.203Z
---

# Budget module

User guide: `docs/budget.en.md` and `docs/budget.fr.md`. Enabled with
`BOSCO_MODULES=...,budget`. Manifest right: `people:read` only.

## Rules

- Grain: team x year, amounts in integer cents (0 to below 10^12), years
  2000-2100. Plaintext in the `module_budget` schema.
- Only the team's owner reads or writes; another team, or a row of one,
  answers 404 (`team_not_found`, `<kind>_not_found`).
- Allocation per team, year and line (`headcount`, `licences`, `expenses`).
- Open positions: `title` (1-200), start month, estimated yearly cost (never a
  salary), state open, filled or cancelled.
- Licences: `name` (1-200), `vendor` (0-200), `seats` (1-100000), unit cost,
  billing monthly (x12) or yearly (x1), optional renewal date.
- Expenses: date, `label` (1-200), amount, free `category` (0-60).
- Routes under `/api/modules/budget`: `GET overview?team&year`,
  `PUT allocations`, GET/POST/PATCH/DELETE on `positions`, `licences`,
  `expenses`; `GET licences?renewingFrom&renewingTo` (inclusive, at most 366
  days, all the manager's teams, for the home page). `PATCH` takes any subset;
  `teamId` is refused.

## Overview

Used: headcount = yearly cost of open and filled positions starting in the year
(an estimate, not prorated); licences = yearly cost of the year's licences;
expenses = their sum. Left = allocated - used, may be negative; allocated is 0
when unset. `expenseCategories` = the team's distinct earlier categories.

## Training, GDPR, handover

- Training stays in career; the web page links to it, no amount in budget.
- Export: only when a manager exports themselves, a `modules.budget` section
  `{allocations, positions, licences, expenses}` with the rows they wrote
  (list-route shapes); no section for anyone else. Erasing a manager deletes
  the rows they wrote; free text naming someone is not erased.
- Teams never change owner in the core, so no handover event. No purge, no
  jobs.

## Web

`apps/web/src/budget/`, page `#budget`, sidebar entry and home card only when
the module is enabled. `budget-api.ts` (typed client calls), `budget-panel.tsx`
(team and year pickers, overview, allocation form), `row-kinds.ts` (the three
row kinds: fields, columns, body), `row-section.tsx` (generic list and form),
`renewals-card.tsx` (home card, licences renewing in the next 30 days),
`budget.css`. The Training row never calls career's API: it links to `#teams`
when career runs. Tests: `apps/web/test/budget.test.tsx`,
`apps/web/e2e/budget.spec.ts`.

## Tests

`crates/bosco-api/tests/budget/` (routes, rights, GDPR, real Postgres) and the
`team_headcount` case in `crates/bosco-api/tests/module_contract/`. See
[modules](../architecture/modules.md).
