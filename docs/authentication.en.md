# Authentication

English · [Français](authentication.fr.md)

One bosco install serves one company. It runs in one of two modes, chosen
by `GOOGLE_AUTH_ENABLED`:

- **local mode** (the default): one manager on their own machine, no
  sign-in;
- **Google mode** (`GOOGLE_AUTH_ENABLED=true`): managers sign in with their
  Google Workspace account; bosco keeps no passwords.

## Local mode (default)

For one manager running bosco on their own machine. Nothing to configure
but `DATABASE_URL`.

- No sign-in screen. At startup, after the migrations, the API creates one
  implicit manager account if it is missing: email `manager@localhost`,
  display name "Local manager". Every request acts as that account; no
  cookie is used.
- `GET /api/auth/login`, `GET /api/auth/callback` and
  `POST /api/auth/logout` and `POST /api/auth/logout-everywhere` answer 404. `GET /api/auth/me` returns the
  account with `"mode": "local"`.
- The API listens on `127.0.0.1` only. `HOST` (optional) can change the
  address, but it must be a loopback IP literal (`127.0.0.1` or `::1`);
  anything else refuses startup.
- Only the app's own origin is accepted. A request gets 403 when its
  `Host` is not a loopback name, when its `Origin` (if sent) is anything
  but exactly `http://<Host>` (another loopback port or name is another
  origin, so it is refused too), when the browser marks it
  `Sec-Fetch-Site: cross-site`, or when it carries `X-Forwarded-For`,
  `Forwarded` or `Via` (it went through a proxy). This protects against
  other websites open in the same browser (CSRF, DNS rebinding).
- In development (`pnpm dev`), the Vite dev server rewrites `Origin` to the
  API's for the pages it serves itself on loopback, so the web app keeps
  working on its own port.

Limits:

- Any local OS user, and any program running on the machine, can act as
  the manager: no request is authenticated. Local mode is for one person
  per machine; on a shared host, use Google mode.
- The mode is chosen once per install: switching leaves the other mode's
  accounts, and their data, unreachable.
- In a container, local mode is `docker compose up -d bosco-local` (Linux
  only: it uses host networking, so the port is on the host itself). Run it
  only on a single-user machine, and never expose the port beyond
  `127.0.0.1`.
- Never put a reverse proxy, or a dev server exposed on the LAN, in front
  of local mode: whoever reaches it would be the manager.

### In the web app

The Settings page's (`#settings`) Account panel shows "Working as Local manager (local
mode)". There is no sign-in link and no sign-out button.

## Google mode

Set `GOOGLE_AUTH_ENABLED=true` for an install shared by the company's
managers. The rest of this guide describes this mode.

### Who can sign in

Any Google account of the company's Workspace domain
(`GOOGLE_WORKSPACE_DOMAIN`) with a verified email signs itself in as a
manager: its account is created at its first login. There is no
administrator, no invitation and no role. The domain is checked on the
`hd` claim of the Google ID token, not on the email suffix, so a personal
Gmail address or an account of another Workspace cannot get in.

### Creating the Google OAuth client

In the [Google Cloud console](https://console.cloud.google.com/):

1. Create a project inside the company's Workspace organisation.
2. OAuth consent screen: user type "Internal" (only accounts of the
   organisation can consent).
3. Credentials > Create credentials > OAuth client ID, application type
   "Web application".
4. Authorized redirect URI: `<PUBLIC_URL>/api/auth/callback`, for example
   `https://bosco.example.com/api/auth/callback`.
5. Copy the client ID and client secret into the API's environment.

### Configuration

The API reads these variables (sample in `apps/api/.env.example`). With
`GOOGLE_AUTH_ENABLED=true`, it refuses to start if one is missing or
invalid. In local mode, `DATABASE_URL` alone is required, and a Google
variable that is set refuses startup with a message naming it, rather than
being ignored.

| Variable                  | Value                                                                               |
| ------------------------- | ----------------------------------------------------------------------------------- |
| `DATABASE_URL`            | the Postgres database                                                               |
| `GOOGLE_AUTH_ENABLED`     | `true` for Google mode; unset or `false` for local mode                             |
| `PUBLIC_URL`              | public origin of the install, no path; `https`, except on `localhost`               |
| `GOOGLE_CLIENT_ID`        | the OAuth client ID                                                                 |
| `GOOGLE_CLIENT_SECRET`    | the OAuth client secret                                                             |
| `GOOGLE_WORKSPACE_DOMAIN` | the company's Workspace domain, e.g. `example.com`; labels of at most 63 characters |

`HOST` is optional in this mode: unset, the API listens on every interface.

At startup the API applies pending migrations before it listens (see the
[database guide](database.en.md)).

### Routes

- `GET /api/auth/login`: redirects to Google (authorization code flow with
  PKCE). With `?silent=1` the Google request adds `prompt=none` (same
  state, nonce, PKCE, `hd` hint and checks): Google answers without showing
  anything, or with an error.
- `GET /api/auth/callback`: Google redirects back here. On success the
  browser gets a session cookie and returns to the web app. On failure it
  returns to the web app with `?auth_error=denied` (account not allowed:
  wrong domain, unverified email, or an email already held by another
  Google account) or `?auth_error=failed` (the exchange with Google
  failed, or a database error while signing in; only the error's name and
  code are logged). Neither creates an account or a session.
  After a silent start, the Google errors `login_required`,
  `interaction_required`, `consent_required` and
  `account_selection_required`, or an account refused by the domain checks,
  bring the browser back to the web app signed out, with no `auth_error`.
  Google's errors are only read once the state matched: a forged callback
  still gets `?auth_error=failed`, and any other error keeps it too.
  The `name` claim from Google becomes the display name only if it passes
  the people display-name rule (trimmed, 1 to 200 characters, a letter or
  a number, no control or format character except ZWJ and ZWNJ);
  otherwise the display name is the email and sign-in continues.
- `GET /api/auth/me`: the signed-in manager (`id`, `email`, `displayName`,
  `personId`, the person the account is linked to or null, and `"mode": "google"`), or 401.
- `POST /api/auth/logout`: deletes the session and clears the cookie;
  answers 204. Refused with 403 unless the `Origin` header is `PUBLIC_URL`.
- `POST /api/auth/logout-everywhere`: deletes every session of the
  signed-in account (all browsers and devices) and clears the cookie;
  answers 204. 401 without a valid session; 403 unless the `Origin` header
  is `PUBLIC_URL`.

Every write request (any method but `GET`, `HEAD` and `OPTIONS`) to a
signed-in route follows the same rule: its `Origin` header must be
`PUBLIC_URL`, else 403 (protection against CSRF).

Writes (`POST`, `PUT`, `PATCH`, `DELETE`) to a signed-in route also count
against the account: past 60 in a fixed 60-second window, the API answers
429 with `Retry-After`. Reads are never counted. The limit is fixed (no
setting), kept in memory, so it assumes one API instance per install. The
first refusal in a window logs a warning with the account id.

### In the web app

The Settings page's (`#settings`) Account panel asks `GET /api/auth/me` who is signed in:

- signed out (401): a "Sign in with Google" link to `/api/auth/login`;
- signed in: the manager's name and email, and a "Sign out" button
  (`POST /api/auth/logout`), which brings back the signed-out state; a "Sign out everywhere" button
  (`POST /api/auth/logout-everywhere`) does the same for every session; if either call fails, the panel asks
  `GET /api/auth/me` again and shows the signed-out state when it answers 401,
  and a failure alert otherwise;
- when `personId` is set: "Export my data" (both modes) and, in Google mode
  only, "Delete my account and data", behind a confirm step; success signs
  the manager out. In local mode the API refuses it too:
  `DELETE /api/people/{id}` on the implicit manager's own person answers
  409 `local_self_erasure` and deletes nothing;
- after a refused sign-in, `?auth_error=denied` shows "This account is not
  allowed to sign in to this install." and `?auth_error=failed` shows
  "Sign-in failed. Please try again."; the parameter is then removed from
  the address bar, so a reload does not show it again.

If the check fails (network error, 5xx, 403), the panel shows only "We
could not check your session. Please try again later.", with no link and
no button.

The web app calls the API with relative URLs only: the API serves it (the
Vite dev server proxies `/api`), so every call is same-origin, which the
session cookie and the `Origin` check rely on.

### Sessions

The session cookie (`__Host-bosco_session`) is HttpOnly, Secure and
SameSite=Lax. A session lasts 1 hour from sign-in, fixed (no setting):
using it does not extend it, and the cookie `Max-Age` is 3600. Sessions
live in the database, so logging out revokes them. Sessions older than one
hour are purged at each login. Sessions opened before the upgrade to this
version stop working one hour after their creation (checked when the
session is looked up; no migration). A new sign-in ends the session the
browser held before.

When the API answers 401, a browser where a manager signed in with Google
(marker `bosco.googleSignedIn` in `localStorage`, set when
`/api/auth/me` answers in Google mode, cleared at sign-out) goes through
`/api/auth/login?silent=1`, at most once every 5 minutes for the whole
browser (`bosco.silentSignInAt`); within that window it stays on the
signed-out panel. The section (any plain `#word` hash: `#people`, `#person-<id>`,
`#teams`, `#plan-builder`, `#settings`) is restored afterwards. Never on `/s` (the
Surveys answer page), and a link token is never stored as the section.
The "Sign in with Google" link keeps the page the same way: the hash is saved
in `sessionStorage` (`bosco.returnHash`) only, never sent to the server, so a
sign-in opened in a new tab lands on Today.
A half-filled form is lost when the session expires.

## Upgrading

Local mode is the default. An install that already set the Google
variables must add `GOOGLE_AUTH_ENABLED=true` before upgrading: without it
the new version refuses to start.

## Known limits / deferred (Google mode)

- "Sign out" ends only the current session; use "Sign out everywhere"
  to end all of them. A sign-in already in progress on another device when
  "Sign out everywhere" is pressed can still complete: it is a new sign-in,
  after the revocation.
- "Sign out everywhere" ends every session on the server, but another
  browser of the same manager that still has the marker and a live Google
  session signs itself back in silently at its next 401, without a click.
  To cut a device off, sign out of Google there too, or suspend the Google
  account.
- A manager who leaves the company (Google account suspended or removed
  from the domain) loses access within 1 hour: the session expires, and the
  silent sign-in is refused.
- Session cookies are Secure, so the install must be served over HTTPS
  (`localhost` excepted).
