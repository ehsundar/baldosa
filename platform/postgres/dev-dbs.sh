#!/usr/bin/env bash
# RETIRED (ADR-0036): development uses the local container (platform/postgres/dev-local.sh). This made the old
# development database on the VM's PostgreSQL, next to production and staging (ADR-0032, ADR-0034); it stays
# until the owner drops that database, its roles and its pg_hba.conf rule.
# Idempotent: safe to re-run. Run by platform/postgres/setup-host.sh, or from any machine with `just dev-dbs`.
#
#   sudo platform/postgres/dev-dbs.sh [--apps "identity tiles todos cms store messaging"]
#
# One database, `baldosa_dev`, with a schema per app and the shared `bus` schema (platform-db.sh). Each app
# has a login role `<app>_dev` with the password `<app>_dev`, owning its schema; `bus_dev` owns the bus.
# These credentials are NOT secrets and are committed on purpose: what keeps them safe is where they work
# and what they can open.
#   - Every dev role is a member of the NOLOGIN group `dev`; pg_hba.conf admits `+dev` only over TCP from
#     the WireGuard VPN (10.77.77.0/24). The VM itself reaches them on its VPN address, 10.77.77.1, so
#     every machine uses the same URLs. No socket, no loopback, no container network.
#   - CONNECT on the production and staging databases is revoked from PUBLIC (setup-host.sh), so a dev
#     role cannot open them. Dev roles are never superuser and never CREATEROLE.
#   - CREATEDB, because `sqlx::test` creates a database per test; those are owned by the dev role. Its
#     bookkeeping schema `_sqlx_test` in baldosa_dev is shared by every dev role (owned by `dev`).
#   - The dev database is not backed up (the backup role gets no CONNECT on it).
# It only adds to pg_hba.conf and reloads PostgreSQL; it never restarts it, and never drops anything.
set -euo pipefail

apps="identity tiles todos cms store messaging mosaic stats scribe"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --apps) apps="${2:?--apps needs a list}"; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }

pg_version=17
hba="/etc/postgresql/$pg_version/main/pg_hba.conf"
vpn_subnet="10.77.77.0/24"
hba_line="host    all       +dev      $vpn_subnet         scram-sha-256"

log() { printf 'dev-dbs: %s\n' "$*" >&2; }
psql_root() { sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 "$@"; }
valid_name() { [[ "$1" =~ ^[a-z][a-z0-9_]{0,36}$ ]]; }

if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = 'dev'")" ]]; then
    psql_root -c "CREATE ROLE dev NOLOGIN"
    log "created group role dev"
fi

for name in $apps bus; do
    valid_name "$name" || { log "refusing odd name '$name'"; exit 1; }
    role="${name}_dev"
    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$role'")" ]]; then
        psql_root -c "CREATE ROLE \"$role\" LOGIN CREATEDB IN ROLE dev PASSWORD '$role'"
        log "created role $role"
    fi
    psql_root -c "ALTER ROLE \"$role\" LOGIN CREATEDB NOSUPERUSER NOCREATEROLE PASSWORD '$role'" \
        -c "SET client_min_messages = warning" -c "GRANT dev TO \"$role\""
done

# From a file it sources platform-db.sh; `just dev-dbs` sends both over ssh, platform-db.sh first.
# shellcheck source=platform/postgres/platform-db.sh
declare -F ensure_platform_db >/dev/null || source "$(dirname "${BASH_SOURCE[0]}")/platform-db.sh"
# shellcheck disable=SC2086
ensure_platform_db baldosa_dev _dev $apps

ensure_sqlx_test_schema baldosa_dev dev

if ! grep -qF -- "$hba_line" "$hba"; then
    printf '# Development roles (group dev), VPN only: platform/postgres/dev-dbs.sh, ADR-0032.\n%s\n' \
        "$hba_line" >>"$hba"
    log "added the dev rule to $hba"
fi
psql_root -c "SELECT pg_reload_conf()" >/dev/null

log "done: baldosa_dev (schemas $apps, bus)"
