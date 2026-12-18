#!/usr/bin/env bash
# Local backup + restore rehearsal (platform/docs/runbooks/backup-restore.md). Runs on a developer machine only.
#
#   platform/backup/rehearse.sh              dump the dev database (baldosa_dev on the VM over the VPN,
#                                            ADR-0032; MinIO from `just infra-up`) with the backup image, upload it to local MinIO
#                                            (bucket baldosa-backups), restore it into a throwaway
#                                            postgres:17 container and compare exact row counts.
#   platform/backup/rehearse.sh --from-key KEYskip the dump: fetch KEY from the bucket configured by the
#                                            caller's R2_BACKUP_* variables (default: local MinIO),
#                                            restore it into the throwaway container and print counts.
#
# Everything it starts is removed on exit. It never writes to the dev database.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
network="${REHEARSAL_NETWORK:-baldosa_default}"
image="${BACKUP_IMAGE:-baldosa-backup:local}"
scratch="baldosa-restore-rehearsal-$$"
scratch_password="rehearsal-only"
workdir="$(mktemp -d)"

from_key=""
if [[ "${1:-}" == "--from-key" ]]; then
    from_key="${2:?--from-key needs an object key, e.g. pg/2026/12/24.dump}"
fi

cleanup() {
    docker rm -f "$scratch" >/dev/null 2>&1 || true
    rm -rf "$workdir"
}
trap cleanup EXIT

say() { printf '\n== %s\n' "$*"; }

docker network inspect "$network" >/dev/null 2>&1 \
    || { echo "network $network not found: run 'just infra-up' first" >&2; exit 1; }

say "building $image"
docker build -q -t "$image" "$repo_root/platform/backup" >/dev/null

# Local MinIO defaults (the dev stand-in for R2); a caller may override them for --from-key.
store_env=(
    -e "R2_BACKUP_ENDPOINT=${R2_BACKUP_ENDPOINT:-http://minio:9000}"
    -e "R2_BACKUP_PROVIDER=${R2_BACKUP_PROVIDER:-Minio}"
    -e "R2_BACKUP_ACCESS_KEY_ID=${R2_BACKUP_ACCESS_KEY_ID:-baldosa-dev}"
    -e "R2_BACKUP_SECRET_ACCESS_KEY=${R2_BACKUP_SECRET_ACCESS_KEY:-baldosa-dev-secret}"
    -e "R2_BACKUP_BUCKET=${R2_BACKUP_BUCKET:-baldosa-backups}"
)
# Source database: Baldosa's dev database on the VM over the VPN by default (ADR-0032). REHEARSAL_SOURCE_*
# point it at another server (e.g. a throwaway copy filled with synthetic rows).
dev_db_env=(
    -e "PGHOST=${REHEARSAL_SOURCE_HOST:-db.vpn.internal}"
    -e "PGUSER=${REHEARSAL_SOURCE_USER:-baldosa_dev}"
    -e "PGPASSWORD=${REHEARSAL_SOURCE_PASSWORD:-baldosa_dev}"
    -e "PGDATABASE=${REHEARSAL_SOURCE_DATABASE:-baldosa_dev}"
)
run() {
    docker run --rm --network "$network" "${store_env[@]}" -e "BACKUP_PREFIX=${BACKUP_PREFIX:-pg}" "$@"
}

if [[ -z "$from_key" ]]; then
    say "creating bucket ${R2_BACKUP_BUCKET:-baldosa-backups} in local MinIO (idempotent)"
    # shellcheck disable=SC2016 # expanded inside the container
    run --entrypoint sh "$image" -c \
        '. /usr/local/lib/baldosa-backup/lib.sh && setup_remote \
         && RCLONE_CONFIG_STORE_NO_CHECK_BUCKET=false rclone mkdir "store:$R2_BACKUP_BUCKET"'

    say "row counts in the source database"
    run "${dev_db_env[@]}" "$image" row-counts >"$workdir/source.tsv"
    cat "$workdir/source.tsv"

    say "backup: pg_dump -Fc → MinIO"
    key="$(run "${dev_db_env[@]}" "$image" backup)"
    echo "uploaded: $key"
else
    key="$from_key"
fi

say "starting throwaway postgres:17 ($scratch)"
docker run -d --rm --name "$scratch" --network "$network" \
    -e POSTGRES_USER=baldosa -e POSTGRES_PASSWORD="$scratch_password" -e POSTGRES_DB=postgres \
    postgres:17 >/dev/null
for _ in $(seq 1 60); do
    docker exec "$scratch" pg_isready -U baldosa -d postgres >/dev/null 2>&1 && break
    sleep 1
done
docker exec "$scratch" pg_isready -U baldosa -d postgres >/dev/null

say "restore: $key → $scratch/baldosa"
run -e PGHOST="$scratch" -e PGUSER=baldosa -e PGPASSWORD="$scratch_password" -e PGDATABASE=baldosa \
    "$image" restore "$key" --target-db baldosa >"$workdir/restored.tsv"
cat "$workdir/restored.tsv"

say "applied migrations in the restored database"
docker exec "$scratch" psql -X -U baldosa -d baldosa -At \
    -c "SELECT version || ' ' || description FROM _sqlx_migrations ORDER BY version" || true

if [[ -n "$from_key" ]]; then
    say "done: restored $key ($(wc -l <"$workdir/restored.tsv" | tr -d ' ') tables); no source to compare against"
    exit 0
fi

say "comparing row counts (source vs restored)"
if diff -u "$workdir/source.tsv" "$workdir/restored.tsv"; then
    tables=$(wc -l <"$workdir/source.tsv" | tr -d ' ')
    rows=$(awk -F '\t' '{ s += $2 } END { print s + 0 }' "$workdir/source.tsv")
    say "REHEARSAL PASSED: $tables tables, $rows rows, identical counts"
else
    say "REHEARSAL FAILED: row counts differ"
    exit 1
fi
