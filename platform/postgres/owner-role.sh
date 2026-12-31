#!/usr/bin/env bash
# The owner's own login on the VM's PostgreSQL, for debugging with psql over the VPN (ADR-0032 §6).
# Idempotent: safe to re-run; run by setup-host.sh and dev-dbs.sh, or with `just owner-role`.
#
#   sudo platform/postgres/owner-role.sh [--rotate]
#
# Role `owner`: a member of every app's role (production, staging and dev), so it has their full rights
# in every app's schema. It is deliberately NOT a superuser: no file access, no COPY … PROGRAM, no role
# administration. It logs in only over TCP from the WireGuard VPN (10.77.77.0/24), with a random password
# appended to /root/platform-db-credentials (mode 600) on creation or --rotate, never printed or committed.
set -euo pipefail

rotate=""
[[ "${1:-}" == --rotate ]] && rotate=1

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }

pg_version=17
hba="/etc/postgresql/$pg_version/main/pg_hba.conf"
creds=/root/platform-db-credentials
vpn_subnet="10.77.77.0/24"
hba_line="host    all       owner     $vpn_subnet         scram-sha-256"

log() { printf 'owner-role: %s\n' "$*" >&2; }
psql_root() { sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 "$@"; }

password=""
if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = 'owner'")" ]]; then
    password="$(openssl rand -hex 24)"
    psql_root -c "CREATE ROLE owner LOGIN NOSUPERUSER NOCREATEROLE CREATEDB PASSWORD '$password'"
    log "created role owner"
elif [[ -n "$rotate" ]]; then
    password="$(openssl rand -hex 24)"
    psql_root -c "ALTER ROLE owner PASSWORD '$password'"
    log "rotated the password of owner"
fi
psql_root -c "ALTER ROLE owner NOSUPERUSER NOCREATEROLE"

# Every app's role in every environment (they own the schemas of baldosa, baldosa_staging and baldosa_dev,
# ADR-0034), and every role that owns a database other than the built-in ones (test databases, and the
# databases of the earlier layout until they are dropped).
apps="identity tiles todos cms store messaging mosaic stats scribe bus"
roles="$(psql_root -At -c "SELECT rolname FROM pg_roles
    WHERE rolname ~ '^($(echo $apps | tr ' ' '|'))(_staging|_dev)?\$'
    UNION SELECT DISTINCT pg_get_userbyid(datdba) FROM pg_database
    WHERE datname NOT IN ('postgres', 'template0', 'template1') AND pg_get_userbyid(datdba) <> 'postgres'")"
for r in $roles; do
    psql_root -c "SET client_min_messages = warning" -c "GRANT \"$r\" TO owner"
done
log "owner is a member of: $(echo $roles)"

if ! grep -qF -- "$hba_line" "$hba"; then
    printf '# The owner, every database, VPN only: platform/postgres/owner-role.sh, ADR-0032.\n%s\n' \
        "$hba_line" >>"$hba"
    log "added the owner rule to $hba"
fi
psql_root -c "SELECT pg_reload_conf()" >/dev/null

if [[ -n "$password" ]]; then
    umask 077
    printf '%s  postgres://owner:%s@db.vpn.internal:5432/<database>   (VPN only)\n' \
        "$(date -u +%FT%TZ)" "$password" >>"$creds"
    log "password appended to $creds"
fi
