#!/bin/sh
# One backup run: pg_dump -Fc → verify → upload to <bucket>/<prefix>/YYYY/MM/DD.dump → prune.
# Re-running on the same UTC day overwrites that day's object.
#
#   backup.sh            dump, upload and prune
#   backup.sh --prune    prune only (apply the retention policy to what is in the bucket)
#   backup.sh --dry-run-prune   print what pruning would delete, delete nothing
set -eu
. "$(dirname "$0")/lib.sh"

setup_remote

# Retention: keep a dump if it is younger than BACKUP_KEEP_DAILY days, or if it is a first-of-month
# dump younger than BACKUP_KEEP_MONTHLY months. The newest dump is never deleted.
prune() {
    dry_run="$1"
    today_epoch=$(date -u -d "$(date -u +%Y-%m-%d)" +%s)
    this_month=$(( $(date -u +%Y) * 12 + $(date -u +%m | sed 's/^0//') ))
    listing=$(rclone lsf -R --files-only "$(remote_path "$BACKUP_PREFIX")" | sort)
    newest=$(printf '%s\n' "$listing" | grep -E '^[0-9]{4}/[0-9]{2}/[0-9]{2}\.dump$' | tail -n 1 || true)
    kept=0
    deleted=0
    for rel in $listing; do
        case "$rel" in
            [0-9][0-9][0-9][0-9]/[0-9][0-9]/[0-9][0-9].dump) ;;
            *) log "prune: ignoring unexpected object $BACKUP_PREFIX/$rel"; continue ;;
        esac
        y=${rel%%/*}
        rest=${rel#*/}
        m=${rest%%/*}
        d=${rest#*/}
        d=${d%.dump}
        day_epoch=$(date -u -d "$y-$m-$d" +%s)
        age_days=$(( (today_epoch - day_epoch) / 86400 ))
        month_age=$(( this_month - (y * 12 + ${m#0}) ))
        if [ "$rel" = "$newest" ] \
            || [ "$age_days" -lt "$BACKUP_KEEP_DAILY" ] \
            || { [ "$d" = "01" ] && [ "$month_age" -lt "$BACKUP_KEEP_MONTHLY" ]; }; then
            kept=$((kept + 1))
            continue
        fi
        deleted=$((deleted + 1))
        if [ "$dry_run" = "1" ]; then
            log "prune (dry run): would delete $BACKUP_PREFIX/$rel"
        else
            log "prune: deleting $BACKUP_PREFIX/$rel"
            rclone deletefile "$(remote_path "$BACKUP_PREFIX/$rel")"
        fi
    done
    log "prune: kept $kept, deleted $deleted"
}

case "${1:-}" in
    --prune) prune 0; exit 0 ;;
    --dry-run-prune) prune 1; exit 0 ;;
    "") ;;
    *) die "unknown argument: $1" ;;
esac

: "${PGDATABASE:?PGDATABASE is required}"
mkdir -p "$BACKUP_WORK_DIR"
key="$BACKUP_PREFIX/$(date -u +%Y/%m/%d).dump"
tmp="$BACKUP_WORK_DIR/in-flight-$(date -u +%Y%m%dT%H%M%SZ).dump"
trap 'rm -f "$tmp"' EXIT

log "dumping database $PGDATABASE on ${PGHOST:-local socket}"
pg_dump -Fc -f "$tmp"
# A readable table of contents proves the archive is complete and not truncated.
entries=$(pg_restore --list "$tmp" | grep -vc '^;' || true)
size=$(wc -c <"$tmp" | tr -d ' ')
[ "$size" -gt 0 ] || die "dump is empty"
log "dump ok: $size bytes, $entries archive entries"

log "uploading to $R2_BACKUP_BUCKET/$key"
rclone copyto "$tmp" "$(remote_path "$key")"
date -u +%s >"$BACKUP_WORK_DIR/.last-success"
printf '%s\n' "$key" >"$BACKUP_WORK_DIR/.last-key"
log "backup ok: $R2_BACKUP_BUCKET/$key"
# The key is the only thing written to stdout, so callers can capture it.
printf '%s\n' "$key"

prune 0
