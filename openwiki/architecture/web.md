---
type: application
title: Web application (React + Vite) and i18n
description: How apps/web boots, calls the API only through the typed client, handles French and English with a persisted language choice, and keeps both locale files in sync.
tags: [web, react, vite, i18n, frontend]
sources:
  - resource: repo://apps/web/src/app.css
  - resource: repo://apps/web/src/people/people-panel.tsx
  - resource: repo://apps/web/src/people/people-api.ts
  - resource: repo://apps/web/src/teams/teams-panel.tsx
  - resource: repo://apps/web/src/teams/team-detail.tsx
  - resource: repo://apps/web/src/teams/teams-api.ts
  - id: openwiki-source-b3f97d6cb262c4910a4638b7
    resource: repo://apps/web/scripts/i18n-check.mjs
  - id: openwiki-source-5ee4ba731c4a5b079c89c801
    resource: repo://apps/web/src/api.ts
  - id: openwiki-source-6788a1b81f508e946f69b478
    resource: repo://apps/web/src/current-page.ts
  - id: openwiki-source-36c627bb09b26171706b3959
    resource: repo://apps/web/src/home-page.tsx
  - id: openwiki-source-723e1217c42eee91c77b2b34
    resource: repo://apps/web/src/i18n/index.ts
  - id: openwiki-source-8e8b395281c4996e784ae3b5
    resource: repo://apps/web/src/main.tsx
  - id: openwiki-source-05840c8669701d4af7524e9e
    resource: repo://apps/web/src/silent-sign-in.ts
  - id: openwiki-source-922a6bd82519e37e775589c1
    resource: repo://apps/web/test/i18n.test.ts
  - id: openwiki-source-03f6dd3375679341910a29c1
    resource: repo://apps/web/vite.config.ts
  - id: openwiki-source-6fe10cfb5ec054ca681eb262
    resource: repo://apps/web/vitest.config.ts
generated: { by: "claude-code", at: "2026-12-08T06:32:38.689Z" }
verified:
  - by: openwiki/0.4.3
    at: 2026-12-10T20:28:33.252Z
---

# Web application (React + Vite) and i18n

`apps/web` (`@bosco/web`) is the React 19 + Vite frontend. It has one page per
screen in one Vite app, selected by the URL hash (no router, see
`src/current-page.ts`): Today (no hash, `#home` or any unknown hash: a
localised date and greeting, plus the career 1:1 cards and a "Today's tasks" card (see [Tasks](../modules/tasks.md)) a "Licences to renew" card (see [Budget](../modules/budget.md)) and an unread feed items card (see [Feeds](../modules/feeds.md)) when those modules are
enabled; an open survey with missing answers adds a "Needs your attention" line, in the 1:1 card when career runs, on its own card otherwise), `#people` (the list), `#person-<id>` (one person's page, People stays highlighted in the sidebar), `#teams`, `#tasks` (tasks module only; falls back to Today when it is off), `#surveys` (surveys module only; falls back to Today when it is off), `#budget` (budget module only, with a sidebar entry; falls back to Today when it is off), `#dora` (dora module only, with a sidebar entry "DORA"; falls back to Today when it is off; see [DORA](../modules/dora.md)), `#feeds` (feeds module only, with a sidebar entry; falls back to Today when it is off; see [Feeds](../modules/feeds.md)), `#plan-builder` (career module only; falls
back to Today when it is off) and `#settings` (Account panel with sign-in and
sign-out, encryption key panel, language switch and API health).
`#encryption-key` opens Settings. Signed out, every hash shows Today with the
sign-in card, language and health, and the hash is kept so signing in lands
on the requested page. Switching pages unmounts the previous page's panels,
so an unsaved form is dropped. In production it is built to `apps/web/dist` and served by the API
(see [Rust API crate](rust-api.md)).

## Entry and rendering

- `index.html` loads `src/main.tsx`, which imports `./i18n` (initialising
  translations before the first render), the self-hosted fonts and the CSS,
  and renders `Root` (given `window.location.pathname`, so public module
  pages get their own screen) inside `StrictMode` into `#root`; a missing
  `#root` throws.
- Scripts: `dev` (Vite), `build` (`tsc --noEmit` then `vite build`),
  `test` (Vitest, jsdom), `test:e2e` (Playwright), `i18n:check`.

## Layout and look

- `HomePage` renders the app shell: a navy sidebar (`nav`, labelled by the
  translated `nav.label`: "Main navigation" in English, "Navigation
  principale" in French) with the bosco anchor logo, an icon per entry, the signed-in manager (initials,
  name, e-mail) at the bottom, and links only to screens
  that exist (Today, and once signed in "My people", "Teams", "Plan builder"
  when the career module runs, and "Settings", as `#` links; the current
  page is marked),
  then the main column with the cards. At phone width the sidebar wraps
  above the content.
- `src/app.css` (imported by `main.tsx`) holds the global look: one sea-teal
  accent (`#0E6E6D`, hover `#094F4E`), white cards with a 1px `#E1E5EA`
  border and 12px radius on a `#F4F6F8` page, inputs and buttons at least
  44px tall, Space Grotesk headings over Inter body text. `src/rows.css`
  holds the list rows the people and teams cards share (`row-avatar`,
  `row-name`, `row-sub`, `row-actions`, `row-more`, `row-danger`) and
  `src/teams/teams.css` the teams card layout; `main.tsx` imports both plus
  the per-feature sheets `src/career/budget.css` (the
  team training budget card), `src/tasks/tasks.css`, `src/surveys/surveys.css`,
  `src/budget/budget.css` (the Budget module), `src/dora/dora.css` and
  `src/feeds/feeds.css`.
- Inter and Space Grotesk are self-hosted (bundled): no CDN or third-party
  font request.

## Talking to the API

`src/api.ts` exports the single module-level client,
`createApiClient('')` from `@bosco/api-client`. Every HTTP call must go
through it, so requests stay typed against the committed contract (see
[OpenAPI contract flow](openapi-contract.md)).

- URLs are relative only: in production the API serves the page, in dev
  `vite.config.ts` proxies `/api` to `http://localhost:3000`. Every call is
  same-origin, which the session cookie and the API's `Origin` checks rely
  on.
- `loadHealth()` (`src/home-page.tsx`) calls `GET /api/health`; a typed
  error, missing data or a transport rejection all map to the `error`
  state.
- The effect that loads health ignores a superseded answer, so React
  StrictMode's double effect in dev cannot race.

## Account panel

`src/auth-panel.tsx` asks `GET /api/auth/me` who is signed in (see the
authentication guide, `docs/authentication.en.md`):

- local mode (`"mode": "local"`): "Working as <name> (local mode)", no
  sign-in link and no sign-out button;
- Google mode, 401: a "Sign in with Google" link to `/api/auth/login`
  (full-page navigation);
- Google mode, signed in: name and email, and a "Sign out" button that calls
  `POST /api/auth/logout` and returns to the signed-out state, and a "Sign
  out everywhere" button that calls `POST /api/auth/logout-everywhere`
  (every session of the manager, on every device) the same way; a failure
  of either keeps the manager signed in and shows a message;
- when `/api/auth/me` gives a `personId` (the person the account is linked
  to, uuid or null), the panel offers "Export my data" (fr "Exporter mes
  données") in both modes, and in Google mode only "Delete my account and
  data" (fr "Supprimer mon compte et mes données"), behind the same confirm
  step as the people screen (`DELETE /api/people/{personId}`). Success signs
  the manager out and disarms the silent re-sign-in marker. Self-deletion is
  not offered in local mode: the API caches the one local account for the
  process;
- Google mode, any 401 after a sign-in (`localStorage` marker
  `bosco.googleSignedIn`): the client middleware in `src/api.ts` calls
  `startSilentSignIn` (`src/silent-sign-in.ts`), one silent attempt through
  `/api/auth/login?silent=1`, at most once per 5 minutes for the whole
  browser (`bosco.silentSignInAt`, shared between tabs; a clock moved back
  far ends the wait), then the section is restored; sessions last 1 hour;
- the explicit "Sign in with Google" link (`/api/auth/login`) also saves the
  plain `#word` hash, in `sessionStorage` only (`bosco.returnHash`, never sent
  to the server), so the section is restored too; a sign-in opened in a new
  tab lands on Today;
- `?auth_error=denied|failed` shows a short message, then is removed from
  the address bar with `history.replaceState`;
- any other failure of the check (network, 5xx, 403) shows only "We could
  not check your session", with no link or button.

## Encryption key panel

`src/crypto/manager-key-panel.tsx` (calls in `manager-key-api.ts`), shown by
the Settings page to a signed-in manager: it reads `GET /api/manager-key`, offers to
create the key (`POST /api/manager-key`, which answers 204 with no body).
When the API reports encryption unavailable,
the panel says so instead of offering creation.

## My people

`src/people/` is the manager's people screens, shown by `HomePage` on `#people` (list and add form) and `#person-<id>` (`person-page.tsx`), only once
`AuthPanel` reports a signed-in manager (`onSignedInChange`):

- `people-api.ts` wraps the typed client calls: `GET /api/people`,
  `POST /api/people`, `PATCH /api/people/{id}` (only the fields that
  changed) and `POST /api/people/{id}/handover` (`toManagerEmail`). It maps
  the answer status to one problem: 400 invalid, 401 signed out,
  403 account not linked yet (sign in again), 404 not managed any more,
  409 conflict, 422 not eligible, 503 busy (try again); anything else or a
  transport rejection is a generic failure.
- `ProblemMessage` shows the alert, worded per action first
  (`people.<action>.problem.<problem>`), else the shared wording
  (`people.problem.<problem>`): a 409 is "email in use" on create, "email
  taken, or this person signs in with it" on edit, and "the new manager
  reports to this person" on a hand-over.
- `people-panel.tsx` lists people and creates them: loading, error and empty states, the list (each person a link to their
  page, with name and email) and an "Add a person" form. A failed list shows a "Try again" button that loads it again; focus
  moves to the panel heading, as the button unmounts. It reloads the list after a create and announces it in its status line.
  Only the latest list load sets the list, so a stale answer is dropped; a create keeps a draft typed meanwhile.
- A person's page (`person-page.tsx`, `person-detail.tsx`) holds the 1:1s, objectives, training plan and career profile
  (career module), the 1:1 notes (example-notes module), a "Back to my people" link, and an inline edit or hand-over form.
  `person-page.tsx` loads the list and finds the person by the `#person-<id>` hash; the id is lowercased, as the API writes
  ids, so a link pasted in capitals opens the same page. A person who is not (or no longer) the manager's shows a "not one of
  your people" message. The Today cards' person links open the page. `person-detail.tsx` runs the writes and
  reloads the list after every successful write (`onChanged`). After a hand-over or erase (`onGone`) only the notice and
  the back link stay, and focus moves to the back link; an `onGone` that ends after the page moved to another person is
  ignored. Focus moves into the form and back to its button when it closes. While a write is pending, Cancel and the
  Edit and Hand over buttons are disabled.
- A person's page has an "Export data" button (`export-file.ts`, `exportPerson` in
  `people-api.ts`): it calls `GET /api/people/{id}/export` through the typed
  client and downloads the answer as
  `bosco-export-<name>-<date>.json`. A failure shows the shared
  `people.problem.*` message; a 404 also reloads the list.
- It also has an "Erase" button (fr "Effacer") behind a confirm step
  naming the person; it calls `DELETE /api/people/{id}`. The stable errors
  get their own messages: 409 `still_manages`, 404 (the list reloads), 429
  (with `Retry-After`) and 503 `erasure_incomplete` (a retry completes).
- The hand-over asks for the new manager's email: the API offers no
  directory of managers, so the manager types it. A 422
  `new_manager_not_eligible` is translated into one message.

## Teams

`src/teams/` is the manager's teams screen, shown on `#teams` once a
manager is signed in. Only the owning manager ever sees a team (the API
answers 404 to anyone else), so there is no owner field: it is always the
signed-in manager. The section says that membership only scopes the data
and that Bosco never shows a number per person.

- `teams-api.ts` wraps `GET/POST /api/teams`, `GET/PATCH /api/teams/{id}`,
  `POST /api/teams/{id}/members` (`personId`) and
  `DELETE /api/teams/{id}/members/{personId}`, and reuses the people
  screen's status-to-problem mapping (`problemFor`, `write`). Opening a team
  loads its detail and `GET /api/people` together, so the add-member picker
  offers only the people I manage now who are not in the team.
- `ProblemMessage` takes `scope="teams"` and reads `teams.<action>.problem.*`
  first, then `teams.problem.*`: on an add, 404 is "not among the people you
  manage any more" and 409 "already in the team"; on a remove, 404 is "no
  longer in the team"; elsewhere 404 is "this team is not among yours any
  more".
- `teams-panel.tsx` has loading, error (with "Try again") and empty states,
  a team count in the card header, the team list (one toggle button per
  team with an initials avatar, `aria-pressed` on the open one) and a "New
  team" form. `team-detail.tsx` shows the open team: its member count and a
  "Rename" toggle (`aria-expanded`) that reveals the rename form (read-only
  while its save is pending, closed again on success), the members with a Remove
  button each (all disabled while a remove is pending; focus moves to the
  team heading once the row is gone) and the "Add a member" form.
- A 404 on loading or renaming the open team closes it, announces it and
  reloads the list; a 404 or 409 on an add, or a 404 on a remove, reloads
  the team. Only the latest load sets the list or the team.
- The list shows no member count: `GET /api/teams` returns only id and name.

## Internationalisation

`src/i18n/index.ts` sets up `i18next` + `react-i18next`:

- Supported languages are exactly `fr` and `en`; `fr` is the default and
  the fallback.
- Resources are bundled JSON (`src/i18n/locales/fr.json`, `en.json`) and
  initialised synchronously (`initAsync: false`), so the first render is
  already translated.
- The choice is persisted in `localStorage` under `bosco.language`. An
  unsupported stored value, or a `getItem` that throws, falls back to `fr`;
  a failed write logs a warning but the switch still happens. The default
  `globalThis.localStorage` is resolved inside the `try` blocks
  (`resolveStorage`), so a browser that throws a `SecurityError` on merely
  reading that property (cookies disabled, sandboxed iframe) is covered too:
  the read falls back to `fr`, and `changeLanguage` still switches the
  language and `<html lang>`.
- `changeLanguage` also sets `<html lang>` for screen readers and spell
  check. The language buttons expose `aria-pressed`.
- "Bosco" and the autonyms "Français" / "English" are deliberately not
  translated.

### Key parity: `pnpm i18n:check`

`apps/web/scripts/i18n-check.mjs` flattens each locale file into dotted keys
and fails if either file misses a key present in the other. Neither locale
is the reference: both must be complete. It runs in the CI `quality` job.
Adding a string means adding the key to both files.

## Tests

- Unit and component tests (Vitest, jsdom, 80 % coverage floor on `src/**`
  except `main.tsx`): `test/home.test.tsx` (default French, typed health
  path, language switch and persistence, error states, people shown only
  when signed in), `test/people-panel.test.tsx` (list states, create, edit,
  hand-over, every status message), `test/teams-panel.test.tsx` (list and
  detail states, create, rename, add and remove members, stale-view
  reloads) and `test/i18n.test.ts` (sync init,
  fallbacks, persistence).
- Browser smoke tests in `e2e/home.spec.ts` and `e2e/teams.spec.ts`, run
  against the built API serving the built app (in local mode, adding a
  person and seeing it listed; creating a team, adding that person to it and
  removing them); see
  [Development workflow](../workflows/development.md).
