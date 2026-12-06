# Budget module

The Budget module keeps the yearly budget of each team you own: what was
allocated, and what is planned or spent, in three lines (headcount, licences,
expenses). Only the owner of a team sees its budget.

## Enabling

Set `BOSCO_MODULES=...,budget` (see [modules](modules.en.md)). Routes live under
`/api/modules/budget/`, for signed-in managers.

## What it holds

One allocation per team, year and line (`headcount`, `licences`, `expenses`),
and three kinds of rows:

- Open positions: `title` (1 to 200 characters), start month, an estimated
  yearly cost for the position (never a person's salary), a state (open,
  filled, cancelled).
- Licences: `name` (1 to 200), `vendor` (0 to 200), `seats` (1 to 100000), unit
  cost, billing `monthly` or `yearly`, optional renewal date. Yearly cost =
  seats x unit cost x 12 (monthly) or x 1 (yearly).
- Expenses: date, `label` (1 to 200), amount, and a free `category` (0 to 60
  characters).

Amounts are integer cents in the install currency, from 0 to below 10^12.
Years run from 2000 to 2100. Rows are stored in plain text in the module schema.

## Rights

Only the owner of a team reads or writes its budget. A team owned by someone
else, or a row of one, answers 404 (`team_not_found`, or `position_not_found`,
`licence_not_found`, `expense_not_found`).

## API

Under `/api/modules/budget`:

- `GET overview?team=&year=`;
- `PUT allocations`;
- `GET`, `POST`, `PATCH {id}`, `DELETE {id}` on `positions`, `licences` and
  `expenses` (the lists take `team` and `year`). `PATCH` takes any subset of
  fields; `teamId` is refused.
- `GET licences?renewingFrom=&renewingTo=`: the licences renewing in that window
  across all your teams, for the home page. Both days are included; the window
  is at most 366 days.

## Overview rules

Per team and year, for each line: allocated (0 when unset), used, and left =
allocated - used (it may be negative).

- Headcount used: the yearly cost of the open and filled positions starting in
  the year. It is an estimate, not prorated by month.
- Licences used: the yearly cost of the year's licences.
- Expenses used: the sum of the year's expenses.
- `expenseCategories`: the team's distinct earlier categories, to suggest one.

## Training

Training stays in [career](career.en.md), with its own budget. The Budget page
links to it and shows no training amount.

## Handover and GDPR

- When a manager exports their own data, the export has a `modules.budget`
  section with the rows they wrote: `allocations` (`teamId`, `year`, `line`,
  `allocatedCents`), `positions`, `licences` and `expenses`, in the shape of
  the list routes. Exporting anyone else (a report, another manager) yields no
  budget section.
- Erasing a manager deletes the rows they wrote. Free text that names someone
  is not erased.
- Teams never change owner in the core, so there is nothing to hand over.
- No purge, no jobs.

## Page

Open `#budget` (sidebar entry "Budget", only when the `budget` module is
enabled; otherwise the address falls back to the Today view). Pick a team (your
own teams; with none, a link to the Teams page) and a year (2000 to 2100,
current year by default).

- Overview: one line per headcount, licences and expenses with the allocated
  amount (type it and Save), the planned or spent amount (a button that opens
  the rows it sums below) and what is left, which may be negative. A Total row
  closes it; the headcount line also shows the team's member count and open
  positions.
- Training: no amount here. With the career module on, it links to the Teams
  page, where each team's training budget is kept; otherwise it says career is
  off.
- Rows, one section at a time, each with list, add, edit and delete: open
  positions (title, start month, yearly cost estimate, state), licences (name,
  vendor, seats, unit cost, monthly or yearly billing, optional renewal date)
  and expenses (date, label, category, amount; categories suggest the team's
  earlier ones). Amounts are typed in the install currency.
- Home: a "Licences to renew" card lists the licences of all your teams that
  renew within 30 days, each linking to the page.
