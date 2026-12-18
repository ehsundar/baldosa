#!/usr/bin/env bash
# Development databases on the VM's PostgreSQL, next to production and staging (ADR-0032). Idempotent:
# safe to re-run. Run by platform/postgres/setup-host.sh, or from any machine with `just dev-dbs`.
#
#   sudo platform/postgres/dev-dbs.sh [--databases "identity tiles finexito cms store bus messaging"]
#
# For every name it creates a login role `<name>_dev` with the password `<name>_dev` and a database
# `<name>_dev` that it owns. These credentials are NOT secrets and are committed on purpose: what keeps
# them safe is where they work and what they can open.
#   - Every dev role is a member of the NOLOGIN group `dev`; pg_hba.conf admits `+dev` only over TCP from
#     the WireGuard VPN (10.77.77.0/24). The VM itself reaches them on its VPN address, 10.77.77.1, so
#     every machine uses the same URLs. No socket, no loopback, no container network.
#   - CONNECT on every production and staging database is revoked from PUBLIC (setup-host.sh), so a dev
#     role cannot open them. Dev roles are never superuser and never CREATEROLE.
#   - CREATEDB, because `sqlx::test` creates a database per test; those are owned by the dev role.
#   - Dev databases are not backed up (the backup role gets no CONNECT on them).
# It only adds to pg_hba.conf and reloads PostgreSQL; it never restarts it.
set -euo pipefail

databases="identity tiles finexito cms store bus messaging"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --databases) databases="${2:?--databases needs a list}"; shift 2 ;;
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

# One-off (ADR-0033): Baldosa's code became `tiles`; its dev role and database follow, data kept. The
# loop below then resets the password to the new name. Remove once every machine has run it.
if [[ -n "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = 'baldosa_dev'")" &&
      -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = 'tiles_dev'")" ]]; then
    psql_root -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = 'baldosa_dev'" >/dev/null
    psql_root -c "ALTER DATABASE baldosa_dev RENAME TO tiles_dev" -c "ALTER ROLE baldosa_dev RENAME TO tiles_dev"
    log "renamed baldosa_dev to tiles_dev (role and database)"
fi

for name in $databases; do
    valid_name "$name" || { log "refusing odd name '$name'"; exit 1; }
    role="${name}_dev"
    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$role'")" ]]; then
        psql_root -c "CREATE ROLE \"$role\" LOGIN CREATEDB IN ROLE dev PASSWORD '$role'"
        log "created role $role"
    fi
    psql_root -c "ALTER ROLE \"$role\" LOGIN CREATEDB NOSUPERUSER NOCREATEROLE PASSWORD '$role'" \
        -c "SET client_min_messages = warning" -c "GRANT dev TO \"$role\""
    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_database WHERE datname = '$role'")" ]]; then
        sudo -u postgres createdb --owner="$role" "$role"
        log "created database $role"
    fi
    psql_root -d "$role" -c "REVOKE ALL ON DATABASE \"$role\" FROM PUBLIC" \
        -c "REVOKE CREATE ON SCHEMA public FROM PUBLIC" \
        -c "ALTER SCHEMA public OWNER TO \"$role\""
done

# The bus crate's offline cache (bus/.sqlx) names its tables unqualified, as role `bus` saw them in CI
# (search path "$user" = bus). Give bus_dev the same view.
if [[ " $databases " == *" bus "* ]]; then
    psql_root -c "ALTER ROLE bus_dev IN DATABASE bus_dev SET search_path = bus, public"
fi

if ! grep -qF -- "$hba_line" "$hba"; then
    printf '# Development roles (group dev), VPN only: platform/postgres/dev-dbs.sh, ADR-0032.\n%s\n' \
        "$hba_line" >>"$hba"
    log "added the dev rule to $hba"
fi
psql_root -c "SELECT pg_reload_conf()" >/dev/null

log "done: $(for n in $databases; do printf '%s_dev ' "$n"; done)"
