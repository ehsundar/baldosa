#!/bin/sh
# Shared helpers for the Baldosa backup container (sourced by entrypoint.sh, backup.sh, restore.sh).
#
# Environment (see platform/env/backup.env.example and platform/docs/runbooks/backup-restore.md):
#   PGHOST, PGPORT, PGUSER, PGPASSWORD, PGDATABASE   libpq connection to the database to dump
#   R2_BACKUP_ENDPOINT                               S3 endpoint (R2: https://<account_id>.r2.cloudflarestorage.com)
#   R2_BACKUP_ACCESS_KEY_ID, R2_BACKUP_SECRET_ACCESS_KEY
#   R2_BACKUP_BUCKET     (default baldosa-backups)
#   R2_BACKUP_PROVIDER   (default Cloudflare; Minio for the local rehearsal)
#   BACKUP_DATABASES     (optional)         space-separated databases to dump, each to <prefix>/<db>/…
#                                           (the platform host Postgres); unset = just PGDATABASE
#   BACKUP_PREFIX        (default pg)       objects are <prefix>/YYYY/MM/DD.dump
#   BACKUP_TIME_UTC      (default 03:00)    daily run time, HH:MM in UTC
#   BACKUP_KEEP_DAILY    (default 30)       keep every dump younger than this many days
#   BACKUP_KEEP_MONTHLY  (default 12)       keep the first-of-month dump for this many months
#   BACKUP_MAX_AGE_SECS  (default 93600)    healthcheck: unhealthy if no success for this long (26 h)
#   BACKUP_WORK_DIR      (default /backups) scratch space for dumps in flight and status files
set -eu

: "${R2_BACKUP_BUCKET:=baldosa-backups}"
: "${R2_BACKUP_PROVIDER:=Cloudflare}"
: "${BACKUP_PREFIX:=pg}"
: "${BACKUP_TIME_UTC:=03:00}"
: "${BACKUP_KEEP_DAILY:=30}"
: "${BACKUP_KEEP_MONTHLY:=12}"
: "${BACKUP_MAX_AGE_SECS:=93600}"
: "${BACKUP_WORK_DIR:=/backups}"

log() {
    printf '%s baldosa-backup: %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >&2
}

die() {
    log "error: $*"
    exit 1
}

# Configure the rclone remote `store:` from the environment (no config file, nothing on disk).
setup_remote() {
    : "${R2_BACKUP_ENDPOINT:?R2_BACKUP_ENDPOINT is required}"
    : "${R2_BACKUP_ACCESS_KEY_ID:?R2_BACKUP_ACCESS_KEY_ID is required}"
    : "${R2_BACKUP_SECRET_ACCESS_KEY:?R2_BACKUP_SECRET_ACCESS_KEY is required}"
    export RCLONE_CONFIG_STORE_TYPE=s3
    export RCLONE_CONFIG_STORE_PROVIDER="$R2_BACKUP_PROVIDER"
    export RCLONE_CONFIG_STORE_ENDPOINT="$R2_BACKUP_ENDPOINT"
    export RCLONE_CONFIG_STORE_ACCESS_KEY_ID="$R2_BACKUP_ACCESS_KEY_ID"
    export RCLONE_CONFIG_STORE_SECRET_ACCESS_KEY="$R2_BACKUP_SECRET_ACCESS_KEY"
    export RCLONE_CONFIG_STORE_REGION=auto
    # The backup token is scoped to one bucket and cannot list or create buckets.
    export RCLONE_CONFIG_STORE_NO_CHECK_BUCKET=true
    export RCLONE_CONFIG=/dev/null
}

remote_path() {
    printf 'store:%s/%s' "$R2_BACKUP_BUCKET" "$1"
}

# Exact row count of every table in the database named by $1, as "schema.table<TAB>count" lines.
row_counts() {
    psql -X -q -v ON_ERROR_STOP=1 -At -F "$(printf '\t')" -d "$1" <<'SQL'
SELECT format('%I.%I', table_schema, table_name),
       (xpath('/row/c/text()',
              query_to_xml(format('SELECT count(*) AS c FROM %I.%I', table_schema, table_name),
                           false, true, '')))[1]::text::bigint
FROM information_schema.tables
WHERE table_type = 'BASE TABLE'
  AND table_schema NOT IN ('pg_catalog', 'information_schema')
ORDER BY 1;
SQL
}
