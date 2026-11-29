---
type: application
title: Web application (React + Vite) and i18n
description: How apps/web boots, calls the API only through the typed client, handles French and English with a persisted language choice, and keeps both locale files in sync.
tags: [web, react, vite, i18n, frontend]
verified:
  - by: openwiki/0.4.3
    at: 2026-11-27T20:00:37.028Z
sources:
  - id: openwiki-source-b3f97d6cb262c4910a4638b7
    resource: repo://apps/web/scripts/i18n-check.mjs
  - id: openwiki-source-36c627bb09b26171706b3959
    resource: repo://apps/web/src/home-page.tsx
  - id: openwiki-source-723e1217c42eee91c77b2b34
    resource: repo://apps/web/src/i18n/index.ts
  - id: openwiki-source-8e8b395281c4996e784ae3b5
    resource: repo://apps/web/src/main.tsx
  - id: openwiki-source-922a6bd82519e37e775589c1
    resource: repo://apps/web/test/i18n.test.ts
  - id: openwiki-source-03f6dd3375679341910a29c1
    resource: repo://apps/web/vite.config.ts
  - id: openwiki-source-6fe10cfb5ec054ca681eb262
    resource: repo://apps/web/vitest.config.ts
generated: { by: "claude-code", at: "2026-11-27T20:00:37.028Z" }
---

# Web application (React + Vite) and i18n

`apps/web` (`@bosco/web`) is the React 19 + Vite frontend. For now it is a
single home page that shows the tagline, the Account panel (sign-in and
sign-out), a language switch and the API health. In production it is built to `apps/web/dist` and served by the API
(see [API application](api.md)).

## Entry and rendering

- `index.html` loads `src/main.tsx`, which imports `./i18n` (initialising
  translations before the first render) and renders `HomePage` inside
  `StrictMode` into `#root`; a missing `#root` throws.
- Scripts: `dev` (Vite), `build` (`tsc --noEmit` then `vite build`),
  `test` (Vitest, jsdom), `test:e2e` (Playwright), `i18n:check`.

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
- `?auth_error=denied|failed` shows a short message, then is removed from
  the address bar with `history.replaceState`;
- any other failure of the check (network, 5xx, 403) shows only "We could
  not check your session", with no link or button.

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
  path, language switch and persistence, error states) and
  `test/i18n.test.ts` (sync init, fallbacks, persistence).
- Browser smoke tests in `e2e/home.spec.ts`, run against the built API
  serving the built app; see
  [Development workflow](../workflows/development.md).
