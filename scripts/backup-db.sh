#!/usr/bin/env bash
# Backup litegen DB. Reads LITEGEN_DATABASE_URL, else LITEGEN__DATABASE_URL, from env, as litegen does.
# Usage: LITEGEN_DATABASE_URL=... ./scripts/backup-db.sh /path/to/backup-dir
# How to put one back, and backups of what runs in Docker: docs/deploying.md, "Backups".
set -euo pipefail

# The dump holds everything in the database: for its owner's eyes only.
umask 077

DEST="${1:-./backups}"
TS=$(date -u +%Y%m%dT%H%M%SZ)
mkdir -p "$DEST"

url="${LITEGEN_DATABASE_URL:-${LITEGEN__DATABASE_URL:-}}"
if [[ -z "$url" ]]; then
  echo "LITEGEN__DATABASE_URL not set" >&2
  exit 1
fi

# needs <program> <what else to do>
needs() {
  command -v "$1" > /dev/null || { echo "$1 isn't installed here. $2 (docs/deploying.md, \"Backups\")" >&2; exit 4; }
}

# Written under another name, so that a backup cut short never passes for one.
part="$DEST/.litegen-${TS}.part"
trap 'rm -f "$part"' EXIT

case "$url" in
  sqlite:*)
    # sqlite path
    path="${url#sqlite://}"; path="${path#sqlite:}"; path="${path%%\?*}"
    [[ -f "$path" ]] || { echo "sqlite file not found: $path" >&2; exit 2; }
    out="$DEST/litegen-${TS}.sqlite"
    needs sqlite3 'A database in the Docker image: docker exec litegen sqlite3 /app/data/litegen.db ".backup /app/data/backup.db"'
    # Use the .backup PRAGMA via sqlite3 CLI — safe under concurrent writes
    sqlite3 "$path" ".backup '$part'"
    ;;
  postgres://*|postgresql://*)
    out="$DEST/litegen-${TS}.sql.gz"
    needs pg_dump 'For docker compose: docker compose exec -T db pg_dump -U litegen -Fc litegen > litegen.dump'
    # The password goes in the environment: any user of the machine can read a
    # command's arguments.
    rest="${url#*://}"; authority="${rest%%/*}"
    if [[ "$authority" == *@* ]]; then
      userinfo="${authority%@*}"
      if [[ "$userinfo" == *:* ]]; then
        password="${userinfo#*:}"
        password="${password//\\/\\\\}"
        PGPASSWORD=$(printf '%b' "${password//%/\\x}") # percent-decoded
        export PGPASSWORD
        url="${url%%://*}://${userinfo%%:*}@${authority##*@}${rest#"$authority"}"
      fi
    fi
    pg_dump "$url" | gzip > "$part"
    ;;
  *)
    echo "unsupported database url: ${url%%:*}://…" >&2
    exit 3
    ;;
esac

mv "$part" "$out"
echo "$out"
