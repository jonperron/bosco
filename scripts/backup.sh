#!/bin/sh
# Dumps the Bosco database of the docker compose `postgres` service into a timestamped file.
# Usage: scripts/backup.sh <directory>
# See docs/backup.en.md. The master key file is not in the dump: back it up apart.
set -eu

if [ "$#" -ne 1 ]; then
  echo "Usage: $0 <directory>" >&2
  exit 2
fi
# The dump holds every manager's wrapped key and all people data: owner-only from the start.
umask 077
mkdir -p "$1"
directory=$(cd "$1" && pwd)
# docker compose finds docker-compose.yml and .env from the repository root.
cd "$(dirname "$0")/.."

file="$directory/bosco-$(date -u +%Y%m%dT%H%M%SZ).dump"
partial="$file.partial"
if [ -e "$file" ]; then
  echo "$file already exists: wait a second and run again." >&2
  exit 1
fi
trap 'rm -f "$partial"' EXIT

# Runs inside the container with its own POSTGRES_* values: no password on any command line.
docker compose exec -T postgres sh -c \
  'exec pg_dump --username="$POSTGRES_USER" --dbname="$POSTGRES_DB" --format=custom' \
  >"$partial"
mv "$partial" "$file"
trap - EXIT

echo "Backup written to $file" >&2
cat >&2 <<'EOF'
Reminder: the master key file (BOSCO_MASTER_KEY_FILE) is not in this dump. Back it up
separately and store it apart from the dumps: without it no private note can be read, and
anyone holding both a dump and the key reads every note. After a master key rotation, keep
the old key as long as you keep dumps taken before the rotation.
EOF
