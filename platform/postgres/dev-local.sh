#!/usr/bin/env bash
# The local development database (ADR-0036): `baldosa_dev` in the `postgres` container of
# tiles/infra/docker-compose.dev.yml, built by the same script as production's, staging's and CI's
# (platform-db.sh, ADR-0034). Idempotent.
#
# The container runs it on its first start (mounted as /docker-entrypoint-initdb.d/10-baldosa-dev.sh);
# `just db-roles` runs it again, for instance after adding an app to `apps` below.
#
# Each app logs in as `<app>_dev` with the password `<app>_dev`, owning its schema; `bus_dev` owns the bus.
# These credentials are NOT secrets: the container publishes its port on 127.0.0.1 only and holds nothing
# but development data. Dev roles are never superuser; CREATEDB because `sqlx::test` makes a database per
# test, whose bookkeeping schema `_sqlx_test` belongs to the group `dev` they share.
set -euo pipefail

# A new app: add its name here and run `just db-roles`.
apps="identity tiles todos cms store messaging mosaic stats scribe"

log() { printf 'dev-local: %s\n' "$*" >&2; }
# Inside the container, as its superuser over the socket (the entrypoint's own server while initialising).
psql_root() { psql -X -q -v ON_ERROR_STOP=1 -U "${POSTGRES_USER:-postgres}" -d postgres "$@"; }

# The compose file mounts this directory at $BALDOSA_PG_SCRIPTS (the init hook is a single file).
# shellcheck source=platform/postgres/platform-db.sh
source "${BALDOSA_PG_SCRIPTS:-$(dirname "${BASH_SOURCE[0]}")}/platform-db.sh"

# Code names that changed (ADR-0038): the old role and schema keep their data under the new name.
rename_platform_app baldosa_dev _dev finexito todos

if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = 'dev'")" ]]; then
    psql_root -c "CREATE ROLE dev NOLOGIN"
    log "created group role dev"
fi
for name in $apps bus; do
    role="${name}_dev"
    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$role'")" ]]; then
        psql_root -c "CREATE ROLE \"$role\" LOGIN CREATEDB IN ROLE dev PASSWORD '$role'"
        log "created role $role"
    fi
    psql_root -c "SET client_min_messages = warning" \
        -c "ALTER ROLE \"$role\" LOGIN CREATEDB NOSUPERUSER NOCREATEROLE PASSWORD '$role'" \
        -c "GRANT dev TO \"$role\""
done

# shellcheck disable=SC2086
ensure_platform_db baldosa_dev _dev $apps
ensure_sqlx_test_schema baldosa_dev dev

log "done: baldosa_dev (schemas $apps, bus)"
