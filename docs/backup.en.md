# Backup and restore

English · [Français](backup.fr.md)

bosco keeps everything in one PostgreSQL database, so a backup is one dump
of that database. Two scripts, `scripts/backup.sh` and `scripts/restore.sh`,
make and replay it for the `postgres` service of the docker compose file.

## What is in a backup

The whole database of the compose `postgres` service: the `core` schema,
the migrations journal, the job queue (`bosco_jobs`) and every module
schema (`module_*`) with its data. An install that Nest ran before also
keeps its old `pgboss` schema, left in place and unused. The script runs `pg_dump --format=custom`
inside the container, with the container's own `POSTGRES_*` values: no
password appears on a command line.

Two things are not in it:

- the Postgres roles, which are cluster-wide;
- the master key file (`BOSCO_MASTER_KEY_FILE`).

Back the master key file up separately, and store it apart from the dumps
(see
[Backing up the master key](crypto-envelope.en.md#backing-up-the-master-key)).
There is no recovery key: losing the file makes every private note
unreadable, and anyone holding a dump and the master key reads every note.

After a master key rotation, keep the old key as long as you keep dumps
taken before the rotation. The API refuses to start under a master key
whose fingerprint does not match the one stored in the database, so a
pre-rotation dump only opens with the pre-rotation key (see
[Rotating the master key](crypto-envelope.en.md#rotating-the-master-key)).

## Making a backup

```bash
scripts/backup.sh /var/backups/bosco
```

The script writes `bosco-YYYYMMDDTHHMMSSZ.dump` (UTC time) in the
directory, creating it if needed. The file and the directory are owner-only
(`umask 077`). The dump is first written to a `.partial` file, renamed once
`pg_dump` succeeds, so a failed run leaves no dump behind. If a file with
the same name exists, the script refuses: wait a second and run again.

To run it every night and keep 30 days, add to the crontab of a user
allowed to use docker:

```cron
15 2 * * * /opt/bosco/scripts/backup.sh /var/backups/bosco
45 2 * * * find /var/backups/bosco -name 'bosco-*.dump' -mtime +30 -delete
```

Copy the dumps off the machine too: a backup on the same disk does not
survive the disk.

## Restoring

1. Stop the Bosco app: `docker compose stop bosco` (`bosco-local` in
   local mode). Keep `postgres` running.
2. Start Postgres if needed, on a fresh volume or an existing one:
   `docker compose up -d postgres`.
3. Run `scripts/restore.sh <dump>`.
4. Start the app with the master key file that matches the dump:
   `docker compose up -d --wait` (add `bosco-local` in local mode).

`restore.sh` refuses a database that already holds tables: it prints "not
empty", exits with 1 and changes nothing. `--force` drops and recreates the
database first. That fails while any client is connected, so stop the app
first, and take a backup of the current state before you force. If the
restore then fails, the database stays empty: restore again from a good
dump.

The script reads the whole dump before it changes anything, so a truncated
file stops it early. It then creates the missing per-module owner roles
(`NOLOGIN`) and restores in a single transaction, stopping at the first
error. Ownership and grants are kept as in the dump.

At startup, the API gives the module roles their login and password back,
re-applies their grants and runs the pending migrations.

## Constraints

- Restore into a database with the same name (`POSTGRES_DB`) as the
  source. Module role names carry a hash of the database name, so under
  another name the module tables stay owned by roles the API does not use.
- Restore only dumps you made and kept owner-only. `pg_restore` runs as the
  Postgres superuser and replays whatever the dump holds.

## Testing a restore

A backup you never restored is a hope. Test a restore regularly, on a
separate machine or in a throwaway compose project:

```bash
COMPOSE_PROJECT_NAME=bosco-restore-test POSTGRES_PORT=55432 docker compose up -d postgres
COMPOSE_PROJECT_NAME=bosco-restore-test scripts/restore.sh <dump>
```

Start the app against it with the master key, check that the notes open,
then remove the project with `docker compose down --volumes` (with the same
`COMPOSE_PROJECT_NAME`).

The automated test `apps/api/test/backup/backup-restore.integration.test.ts`
covers the round trip. `pnpm test:integration` runs it, and it needs docker
compose.
