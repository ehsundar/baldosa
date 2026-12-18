#!/bin/sh
# Restore a pg_dump -Fc archive into a database (dropped and recreated first), then print row counts.
#
#   restore.sh SOURCE [--target-db NAME] [--yes]
#
#   SOURCE        an object key in the backup bucket (e.g. pg/2026/12/24.dump) or a local file path
#   --target-db   database to restore into (default: $PGDATABASE); connects with the PG* variables
#   --yes         required when the target database already exists: it is DROPPED
#
# Production: stop the API first (platform/docs/runbooks/backup-restore.md). The script never stops anything.
set -eu
. "$(dirname "$0")/lib.sh"

source_arg=""
target_db="${PGDATABASE:-}"
confirmed=0
while [ $# -gt 0 ]; do
    case "$1" in
        --target-db) target_db="${2:?--target-db needs a value}"; shift 2 ;;
        --yes) confirmed=1; shift ;;
        -*) die "unknown option: $1" ;;
        *) [ -z "$source_arg" ] || die "only one SOURCE allowed"; source_arg="$1"; shift ;;
    esac
done
[ -n "$source_arg" ] || die "usage: restore.sh SOURCE [--target-db NAME] [--yes]"
[ -n "$target_db" ] || die "no target database: set PGDATABASE or pass --target-db"

if [ -f "$source_arg" ]; then
    dump="$source_arg"
else
    setup_remote
    mkdir -p "$BACKUP_WORK_DIR"
    dump="$BACKUP_WORK_DIR/restore.dump"
    log "fetching $R2_BACKUP_BUCKET/$source_arg"
    rclone copyto "$(remote_path "$source_arg")" "$dump"
fi
pg_restore --list "$dump" >/dev/null || die "$dump is not a readable pg_dump archive"

exists=$(psql -X -At -d postgres -v ON_ERROR_STOP=1 \
    -c "SELECT 1 FROM pg_database WHERE datname = '$(printf '%s' "$target_db" | sed "s/'/''/g")'")
if [ "$exists" = "1" ] && [ "$confirmed" != "1" ]; then
    die "database '$target_db' exists and would be dropped; re-run with --yes"
fi

log "recreating database $target_db on ${PGHOST:-local socket}"
dropdb --if-exists --force --maintenance-db=postgres "$target_db"
createdb --maintenance-db=postgres "$target_db"

log "restoring $dump into $target_db"
pg_restore --no-owner --no-acl --exit-on-error -d "$target_db" "$dump"

log "restore ok; row counts:"
row_counts "$target_db"
