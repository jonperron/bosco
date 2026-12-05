# Installing bosco

English · [Français](install.fr.md)

bosco is one Docker image (the API, a Rust binary, which also serves the web
app and migrates the database at startup) plus PostgreSQL, both started by docker
compose. There are two ways to run it:

- Google mode: a shared install for a company. Compose service `bosco`,
  started by a plain `docker compose up`.
- Local mode: one manager on their own Linux machine, with no sign-in.
  Compose service `bosco-local`, profile `local`, `network_mode: host`.

Choose the mode once per install: switching later leaves the other mode's
accounts unreachable (see the
[authentication guide](authentication.en.md#upgrading)).

## Prerequisites

- Docker Engine with the compose v2 plugin (`docker compose version`), git
  and openssl.
- Network access to build. The image is built from the checkout and tagged
  `bosco:local`; there is no published image. The first build downloads the
  dependencies and takes several minutes.
- Local mode: a Linux host used by one person. Host networking is used, so
  Docker Desktop on macOS or Windows would bind inside its VM.
- Google mode: a Google Workspace domain, a DNS name and a TLS reverse proxy
  in front of the published port.

## Get the code

```bash
git clone https://github.com/jonperron/bosco.git
cd bosco
```

## Configure

```bash
cp .env.example .env
```

Then edit `.env`:

- `POSTGRES_PASSWORD`: database password of the compose Postgres, `bosco`
  by default. Change it on a shared install: the default lets any user of
  the machine in through the loopback port. Letters and digits only (it
  goes into a connection URL). Set it before the first start: Postgres
  keeps the first one.
- `POSTGRES_PORT`: host loopback port of Postgres (5432). Change it if it
  is taken.
- `BOSCO_MASTER_KEY_PATH`: host path of the master key file, `./master-key`
  by default (git-ignored and docker-ignored).
- `BOSCO_PUBLISH` (Google mode): address and port the app is published on,
  `127.0.0.1:3000` by default, for a reverse proxy on the same machine.
- `TRUSTED_PROXIES` (optional): comma-separated IPs or CIDR ranges (IPv4
  and IPv6; IPv4-mapped entries read as IPv4) of the reverse proxies whose
  `X-Forwarded-For` is believed, see
  [Google sign-in](#google-sign-in-google-mode). Unset: no peer is trusted.
  An invalid entry stops startup with a message naming it.
- `PUBLIC_URL`, `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` and
  `GOOGLE_WORKSPACE_DOMAIN` (Google mode): all four are required.
  `PUBLIC_URL` is the public https origin, without a path (plain http only
  on localhost). Local mode refuses to start while any of them is set.
- `PORT` (local mode): the app listens on `127.0.0.1:PORT`, 3000 by
  default.
- `BOSCO_CURRENCY`: the install's one currency for amounts (training
  budgets), an ISO 4217 code in capitals, `EUR` by default. The API refuses
  to start on anything else.
- `BOSCO_MODULES`: modules to enable (see
  [Enabling modules](#enabling-modules)).
- Retention, applied by a daily purge at 03:00 UTC (one run per install).
  Days are whole numbers from 1 to 9999. Each category writes one `purge`
  entry to the audit log (no actor, counts only):
  - `AUDIT_LOG_RETENTION_DAYS`: audit entries older than this are deleted.
    365 by default, `off` keeps them.
  - `DEPARTED_PEOPLE_RETENTION_DAYS`: off by default. A person created
    before the cutoff, with no account, no current report, no owned team and
    no manager attachment current or ended since the cutoff, is erased whole
    (core and every module, enabled or not, as a GDPR erasure). Skipped
    people are counted by reason in the audit entry.
  - `MODULE_RETENTION_DAYS`: `<module>:<days>,...`, none by default. Runs the
    module's `purge` hook (see [the module guide](modules.en.md)). The API
    refuses to start if a named module has no hook; `example-notes` and
    `career` have none, because their 1:1 notes and career paths are not
    time-bounded.
  - `JOB_RETENTION_DAYS`: days the job queue keeps finished jobs, 7 by
    default, cannot be `off` (job payloads name people by id).
  - `SMTP_URL` and `SMTP_FROM`: optional, set both or neither. The relay
    modules send mail through (`mail` right). TLS only: `smtps://` or
    `smtp://...?tls=required`; plain `smtp://` only to a loopback relay.
    Percent-encode the user and password in the URL. The API refuses to
    start if an enabled module declares `mail` and they are unset.

Upgrading: an existing install starts deleting audit entries older than 365
days at the next purge. Set `AUDIT_LOG_RETENTION_DAYS=off` to keep them.

Other notes:

- Any variable of `apps/api/.env.example` set in `.env` reaches the
  container, for example `ONE_ON_ONE_SHARING`.
- `DATABASE_URL` in `.env` is for development only: the containers build
  their own from the `POSTGRES_*` values.
- `API_DOCS_ENABLED=true` serves the OpenAPI JSON at `/api/docs-json`; the
  image has no Swagger UI page at `/api/docs`.
- The image entrypoint is the `bosco-api` binary, so a compose `command:` or
  `docker run bosco <args>` passes its arguments to `bosco-api` (for example
  `rotate-master-key`, see the [crypto guide](crypto-envelope.en.md)). The
  image has no shell.
- Optional: `COMPOSE_PROJECT_NAME` names the compose project, useful to run
  a test install beside another.

## Master key

From the repository directory:

```bash
openssl rand -base64 32 > master-key
chmod 400 master-key
```

The container runs as uid 1000 and must read the file: if `id -u` does not
print 1000, also run `sudo chown 1000 master-key`. It is mounted read-only
at `/run/secrets/bosco-master-key`.

Back it up now, apart from the database dumps (see
[Backing up the master key](crypto-envelope.en.md#backing-up-the-master-key)
and the [backup guide](backup.en.md)). There is no recovery key: losing the
file makes every private note unreadable, and whoever holds a dump and the
key reads every note.

## Google sign-in (Google mode)

Create the OAuth client as described in
[Creating the Google OAuth client](authentication.en.md#creating-the-google-oauth-client),
with the redirect URI `<PUBLIC_URL>/api/auth/callback`. Put a TLS reverse
proxy in front of `BOSCO_PUBLISH` that serves `PUBLIC_URL`. The proxy must
append to or overwrite `X-Forwarded-For` (nginx:
`proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;`, Caddy does it
by default). Only one proxy layer is supported: the per-IP limit on public
module routes reads the right-most hop, and only when the TCP peer is inside
`TRUSTED_PROXIES`. Without it, no peer is trusted (loopback included) and all
public clients share one limit window.

With the compose `bosco` service, a proxy on the host reaches the container
from the gateway of the compose network. Find it, and trust it:

```bash
docker network inspect bosco_default --format '{{(index .IPAM.Config 0).Gateway}}'
# .env
TRUSTED_PROXIES=172.19.0.1/32
```

The gateway changes if the network is recreated: check it again after
`docker compose down`. Every process of the machine that connects to the
published port arrives from that gateway too and could choose its address, so
keep `BOSCO_PUBLISH` on `127.0.0.1`. For a proxy container on the compose
network, trust its own address, which is fixed only if you set it with
`ipv4_address`.

## Start

Google mode:

```bash
docker compose up -d --build --wait
```

This starts `postgres`, then `bosco`. `--build` builds the image from the
checkout: without it, compose reuses any existing `bosco:local` image, even
an old one. `--wait` returns once both are healthy and fails if one turns
unhealthy.

Local mode:

```bash
docker compose up -d --build --wait bosco-local
```

Naming the service enables its profile. This starts `postgres` and
`bosco-local`. Never start it with the Google variables set, never behind a
proxy, and never expose the port beyond 127.0.0.1. Run one mode at a time:
both default to port 3000.

## Check

`docker compose ps` shows `(healthy)` on `postgres` and on `bosco` (or
`bosco-local`). Then:

```bash
curl http://127.0.0.1:3000/api/health
```

It answers `{"status":"ok","version":"...","uptimeSeconds":...}` (on the
`BOSCO_PUBLISH` port in Google mode, on `PORT` in local mode). The image's
healthcheck polls that route. In local mode,
`curl http://127.0.0.1:3000/api/auth/me` returns the implicit manager with
`"mode": "local"`.

## First sign-in

- Google mode: open `PUBLIC_URL` and sign in with an account of the
  Workspace domain. It becomes a manager on first login: no admin, no
  invitation.
- Local mode: open http://127.0.0.1:3000 on the machine. The Account panel
  shows "Working as Local manager (local mode)".

## Enabling modules

Set `BOSCO_MODULES=example-notes` in `.env` (comma-separated list; the image
ships `example-notes` and `career`), then run the same `up` without
`--build`: `docker compose up -d --wait` (add `bosco-local` in local mode).
Compose recreates the app container with the new value, and at startup it
creates the module's role and schema `module_<name>`. An unknown name stops
the app. Disabling a module keeps its data.

Modules are trusted first-party code; read the threat model in the
[modules guide](modules.en.md) first, including the `REVOKE CONNECT` advice
for a shared Postgres cluster.

## Upgrading

1. Take a backup with `scripts/backup.sh` (see the
   [backup guide](backup.en.md)).
2. Read `CHANGELOG.md` for changes to `.env`.
3. Run `git pull`, then `docker compose up -d --build --wait` (add
   `bosco-local` in local mode).

Migrations run at startup, before the app listens.

### Upgrading from the Node image to the Rust image

No `.env` change is needed: the Rust API reads the same variables, with the
same defaults.

1. Stop the old container and let its running jobs finish first: jobs still
   pending in pg-boss are not copied to the new queue.
2. Start the new image as above. On a database that Nest migrated, the first
   start records the migrations of Drizzle's journal
   (`drizzle.__drizzle_migrations`) as applied, without running them, then
   applies any newer ones. Drizzle's table is left untouched.
3. The old `pgboss` schema stays in place, unused. The new queue is in
   `bosco_jobs`.
4. The daily retention purge is scheduled at first start for the next 03:00
   UTC: a purge Nest had not run yet runs then, not at once.

### Rolling back

Redeploy the Nest image you ran before (previous checkout, then `docker
compose up -d --build --wait`). The schema is unchanged, the Drizzle journal
is intact, and sessions and encrypted notes are readable by both. Limits:

- Jobs queued in `bosco_jobs` while on Rust are not seen by Nest, which only
  reads `pgboss`.
- A database created from empty by the Rust image has no Drizzle journal, so
  Nest cannot run on it: such an install cannot roll back.
- Roll back to the Nest build that last migrated the database, not a newer
  one: Rust records migrations newer than Drizzle's journal only on its own
  side, and a newer Nest build would run them again.

## Backup and restore

`scripts/backup.sh` dumps the database and `scripts/restore.sh` replays it;
see the [backup guide](backup.en.md). The master key file is not in the
dump: back it up separately.

## Troubleshooting

If `--wait` reports "container ... is unhealthy", or `docker compose ps`
shows `Restarting`, read `docker compose logs bosco` (or `bosco-local`): the
app logs why it refused to start.

- Environment validation: the app logs one error line per problem, naming
  the variable, for example `GOOGLE_CLIENT_ID is required`,
  `PUBLIC_URL must use https (plain http only on localhost)`,
  `GOOGLE_CLIENT_ID is set but GOOGLE_AUTH_ENABLED is not true: enable it or remove GOOGLE_CLIENT_ID`
  (Google variables left in `.env` in local mode) or
  `BOSCO_MODULES names unknown modules: nope (registered: career, example-notes)`.
  Fix `.env` and run the same `up` again.
- Master key file missing: `up` itself fails with
  `bind source path does not exist: .../master-key`. Compose never mounts
  an empty directory instead.
- Master key unreadable or malformed:
  `cannot read the master key file at /run/secrets/bosco-master-key` (the
  owner is not uid 1000, see above) or `... is not valid base64`.
- Master key mismatch:
  `The master key file does not match the database: it was rotated, or the file is stale ...`.
  The database records the key's fingerprint when the first manager key is
  created. Put back the right file, from your backup. Never generate a new
  one to get past it: the data encrypted under the old key would stay
  unreadable. After a rotation, see
  [Rotating the master key](crypto-envelope.en.md#rotating-the-master-key).
- Postgres not healthy: run `docker compose ps postgres` and
  `docker compose logs postgres`. If the host port is taken, change
  `POSTGRES_PORT`. `password authentication failed for user "bosco"` in the
  app logs means `POSTGRES_PASSWORD` changed after the first start: put the
  first value back, or change the role's password inside Postgres to match.
- Port 3000 taken: change `BOSCO_PUBLISH` (Google mode) or `PORT` (local
  mode).
