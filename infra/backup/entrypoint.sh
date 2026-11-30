#!/bin/sh
# Baldosa backup container entrypoint.
#
#   schedule                 (default) run backup.sh every day at BACKUP_TIME_UTC, forever
#   backup                   one backup now (dump, upload, prune)
#   prune [--dry-run]        apply the retention policy only
#   list                     list dumps in the bucket
#   fetch KEY DEST           download one dump (e.g. fetch pg/2026/12/24.dump /backups/restore.dump)
#   restore SOURCE [...]     see restore.sh
#   row-counts [DB]          exact row count per table (default: $PGDATABASE)
#   healthcheck              exit 0 if the last success (or container start) is recent enough
set -eu
here="$(dirname "$0")"
. "$here/lib.sh"

schedule() {
    mkdir -p "$BACKUP_WORK_DIR"
    date -u +%s >"$BACKUP_WORK_DIR/.started"
    trap 'log "stopping"; exit 0' TERM INT
    case "$BACKUP_TIME_UTC" in
        [0-2][0-9]:[0-5][0-9]) ;;
        *) die "BACKUP_TIME_UTC must be HH:MM, got '$BACKUP_TIME_UTC'" ;;
    esac
    while :; do
        now=$(date -u +%s)
        next=$(date -u -d "$(date -u +%Y-%m-%d) $BACKUP_TIME_UTC:00" +%s)
        [ "$next" -gt "$now" ] || next=$((next + 86400))
        log "next backup at $(date -u -d "@$next" +%Y-%m-%dT%H:%M:%SZ)"
        sleep $((next - now)) &
        wait $! || true
        "$here/backup.sh" || log "backup FAILED (the container healthcheck turns unhealthy after ${BACKUP_MAX_AGE_SECS}s without success)"
    done
}

healthcheck() {
    now=$(date -u +%s)
    ref=0
    for f in "$BACKUP_WORK_DIR/.last-success" "$BACKUP_WORK_DIR/.started"; do
        if [ -f "$f" ]; then
            t=$(cat "$f")
            [ "$t" -gt "$ref" ] && ref=$t
        fi
    done
    [ $((now - ref)) -lt "$BACKUP_MAX_AGE_SECS" ]
}

cmd="${1:-schedule}"
[ $# -eq 0 ] || shift
case "$cmd" in
    schedule) schedule ;;
    backup) exec "$here/backup.sh" ;;
    prune)
        if [ "${1:-}" = "--dry-run" ]; then exec "$here/backup.sh" --dry-run-prune; fi
        exec "$here/backup.sh" --prune
        ;;
    list) setup_remote; exec rclone lsl "$(remote_path "$BACKUP_PREFIX")" ;;
    fetch)
        [ $# -eq 2 ] || die "usage: fetch KEY DEST"
        setup_remote
        exec rclone copyto "$(remote_path "$1")" "$2"
        ;;
    restore) exec "$here/restore.sh" "$@" ;;
    row-counts) row_counts "${1:-${PGDATABASE:?PGDATABASE is required}}" ;;
    healthcheck) healthcheck ;;
    *) die "unknown command '$cmd' (schedule | backup | prune | list | fetch | restore | row-counts | healthcheck)" ;;
esac
