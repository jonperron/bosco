#!/bin/sh
# Restores a dump made by scripts/backup.sh into the docker compose `postgres` service.
# Usage: scripts/restore.sh [--force] <dump-file>
# Refuses a database that already holds tables unless --force, which drops and recreates it.
# Stop the Bosco app first. See docs/backup.en.md.
set -eu

usage() {
  echo "Usage: $0 [--force] <dump-file>" >&2
  exit 2
}

force=false
if [ "${1:-}" = "--force" ]; then
  force=true
  shift
fi
[ "$#" -eq 1 ] || usage
if [ ! -f "$1" ] || [ ! -r "$1" ]; then
  echo "Cannot read the dump file $1" >&2
  exit 2
fi
dump="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
# docker compose finds docker-compose.yml and .env from the repository root.
cd "$(dirname "$0")/.."

# Every command runs inside the container with its own POSTGRES_* values: no password on any
# command line. SQL goes in on stdin.
in_postgres() {
  docker compose exec -T postgres sh -c "$1"
}
PSQL='exec psql --quiet --no-psqlrc --tuples-only --no-align --set=ON_ERROR_STOP=1 \
  --username="$POSTGRES_USER" --dbname="$POSTGRES_DB"'

# Read the whole dump before anything changes: a damaged file stops here, before --force drops
# the database. Restore only dumps you made: pg_restore replays them as the superuser.
in_postgres 'exec pg_restore --file=/dev/null' <"$dump"
list=$(in_postgres 'exec pg_restore --list' <"$dump")

tables=$(echo "select count(*) from pg_class c join pg_namespace n on n.oid = c.relnamespace
  where c.relkind in ('r', 'p') and n.nspname not in ('pg_catalog', 'information_schema')
  and n.nspname not like 'pg_toast%';" | in_postgres "$PSQL")
if [ "$tables" != 0 ]; then
  if [ "$force" != true ]; then
    echo "The database is not empty ($tables tables). Nothing was changed." >&2
    echo "Stop the app, back it up, then rerun with --force to replace it with the dump." >&2
    exit 1
  fi
  # Fails while any client is still connected: stop the app first.
  in_postgres 'dropdb --username="$POSTGRES_USER" "$POSTGRES_DB" &&
    exec createdb --username="$POSTGRES_USER" "$POSTGRES_DB"' </dev/null
fi

# Module tables belong to one Postgres role per module, and roles live outside the dump. Create
# each missing owner without login first: the API gives it its login and password at startup.
roles=$(printf '%s\n' "$list" | awk '!/^;/ && $NF ~ /^bosco_m_[a-z0-9_]+$/ { print $NF }' | sort -u)
for role in $roles; do
  printf 'DO $$BEGIN CREATE ROLE %s NOLOGIN; EXCEPTION WHEN duplicate_object THEN NULL; END$$;\n' \
    "$role"
done | in_postgres "$PSQL"

# One transaction: the first error stops the restore and rolls it back (after --force, the
# database stays empty: restore again from a good dump).
in_postgres 'exec pg_restore --username="$POSTGRES_USER" --dbname="$POSTGRES_DB" \
  --exit-on-error --single-transaction' <"$dump"

echo "Restored $dump" >&2
cat >&2 <<'EOF'
Start the app with the master key file that was in use when this dump was taken (the one
before any later rotation): the API refuses to start under another key, and without it no
private note can be read. At startup it gives the module roles their login back.
EOF
