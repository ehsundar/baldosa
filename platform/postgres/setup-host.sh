#!/usr/bin/env bash
# PostgreSQL 17 on the VM itself, serving the platform's database (ADR-0018, ADR-0019, ADR-0034,
# platform/docs/runbooks/platform.md). Idempotent: safe to re-run; existing roles keep their passwords unless
# --rotate ROLE is given. Run by platform/setup.sh.
#
#   sudo platform/postgres/setup-host.sh [--apps "identity tiles todos cms store messaging ..."] [--rotate ROLE]
#
# What it does (Ubuntu 24.04 or later):
#   - installs postgresql-17 from the PostgreSQL apt repository (PGDG);
#   - native services connect over the Unix socket with `peer` authentication, so they hold no database
#     password: the backup as OS user and role `backup`; baldosa.service as OS user `baldosa`, which the
#     peer map lets log in as each app's own role (platform/postgres/peer-map.sh, ADR-0040);
#   - listens on every address, but pg_hba.conf admits over TCP only the container network
#     (172.30.0.0/24, for containers when an app needs them), the WireGuard VPN (10.77.77.0/24) and loopback, with a
#     password; ufw keeps 5432 closed to the internet;
#   - creates one database, `baldosa` (and `baldosa_staging`), with a schema per app owned by the app's login
#     role (`<app>`, `<app>_staging`) and the shared bus owned by `bus` (platform/postgres/platform-db.sh);
#     CONNECT is revoked from PUBLIC, and no app role has rights on another app's schema;
#   - creates `baldosa_dev` for development (platform/postgres/dev-dbs.sh, ADR-0032);
#   - creates the `owner` role, a member of every app role, VPN only (platform/postgres/owner-role.sh);
#   - creates the `backup` role (pg_read_all_data, socket only, no password);
#   - writes new passwords and connection URLs to /root/platform-db-credentials (mode 600), for the
#     containers and the VPN; nothing secret is printed.
set -euo pipefail

apps="identity tiles todos cms store messaging mosaic stats scribe"
rotate=""
while [[ $# -gt 0 ]]; do
    case "$1" in
        --apps) apps="${2:?--apps needs a list}"; shift 2 ;;
        --rotate) rotate="${2:?--rotate needs a role}"; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }

# A container bridge for apps that need containers (none today); the host is its gateway.
platform_subnet="172.30.0.0/24"
platform_host="172.30.0.1"
vpn_subnet="10.77.77.0/24"
creds=/root/platform-db-credentials
pg_version=17
conf_dir="/etc/postgresql/$pg_version/main"

log() { printf 'setup-host: %s\n' "$*" >&2; }

valid_name() { [[ "$1" =~ ^[a-z][a-z0-9_]{0,40}$ ]]; }

# --- packages -------------------------------------------------------------------------------------
if ! command -v "/usr/lib/postgresql/$pg_version/bin/postgres" >/dev/null 2>&1; then
    log "installing postgresql-$pg_version from apt.postgresql.org"
    apt-get update -q
    apt-get install -y -q postgresql-common ca-certificates
    /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh -y
    apt-get install -y -q "postgresql-$pg_version"
fi

# --- configuration --------------------------------------------------------------------------------
install -d -m 755 "$conf_dir/conf.d"
cat >"$conf_dir/conf.d/10-platform.conf" <<CONF
# Managed by platform/postgres/setup-host.sh. Sized for a 4 GB VM shared with the apps.
listen_addresses = '*'
password_encryption = scram-sha-256
max_connections = 100
shared_buffers = 512MB
effective_cache_size = 1536MB
maintenance_work_mem = 128MB
work_mem = 8MB
wal_compression = on
log_min_duration_statement = 500ms
log_connections = off
log_line_prefix = '%m [%p] %q%u@%d '
timezone = 'UTC'
CONF

hba="$conf_dir/pg_hba.conf"
cat >"$hba" <<HBA
# Managed by platform/postgres/setup-host.sh (ADR-0018, ADR-0019, ADR-0034). One database per environment;
# who may open it is decided by CONNECT (only the app roles), what they see inside by schema ownership.
# Native services use the socket (peer): an OS user as the role of its own name, and the one process
# (OS user baldosa) as each app's role, through the map `baldosa` (pg_ident.conf, peer-map.sh, ADR-0040).
# Containers and the VPN use TCP with a password.
# TYPE  DATABASE                  USER      ADDRESS             METHOD
local   all                       postgres                      peer
local   all                       backup                        peer
local   baldosa,baldosa_staging   all                           peer map=baldosa
host    baldosa,baldosa_staging   all       $platform_subnet    scram-sha-256
host    baldosa,baldosa_staging   all       $vpn_subnet         scram-sha-256
host    baldosa,baldosa_staging   all       127.0.0.1/32        scram-sha-256
host    baldosa,baldosa_staging   all       ::1/128             scram-sha-256
# Development roles (group dev), VPN only: platform/postgres/dev-dbs.sh, ADR-0032.
host    all       +dev      $vpn_subnet         scram-sha-256
HBA
chown postgres:postgres "$hba"
chmod 640 "$hba"

systemctl enable --now "postgresql@$pg_version-main" >/dev/null
systemctl restart "postgresql@$pg_version-main"

# --- firewall -------------------------------------------------------------------------------------
if command -v ufw >/dev/null 2>&1 && ufw status | grep -q "Status: active"; then
    ufw allow from "$platform_subnet" to any port 5432 proto tcp comment 'postgres: containers' >/dev/null
    ufw allow from "$vpn_subnet" to any port 5432 proto tcp comment 'postgres: vpn' >/dev/null
    log "ufw: 5432 open to $platform_subnet and $vpn_subnet only"
else
    log "WARNING: ufw is not active; make sure 5432 is closed to the internet (Hetzner firewall)"
fi

# --- roles and databases --------------------------------------------------------------------------
psql_root() { sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 "$@"; }

umask 077
touch "$creds"
new_password() { openssl rand -hex 32; }

ensure_role() {
    local name="$1" password=""
    valid_name "$name" || { log "refusing odd role name '$name'"; exit 1; }
    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$name'")" ]]; then
        password="$(new_password)"
        psql_root -c "CREATE ROLE \"$name\" LOGIN PASSWORD '$password'"
        log "created role $name"
    elif [[ "$rotate" == "$name" ]]; then
        password="$(new_password)"
        psql_root -c "ALTER ROLE \"$name\" PASSWORD '$password'"
        log "rotated the password of $name"
    fi
    if [[ -n "$password" ]]; then
        printf '%s  postgres://%s:%s@%s:5432/%s\n' "$(date -u +%FT%TZ)" "$name" "$password" \
            "$platform_host" "$2" >>"$creds"
    fi
}

if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = 'backup'")" ]]; then
    psql_root -c "CREATE ROLE backup LOGIN IN ROLE pg_read_all_data"
    log "created role backup"
fi
# Socket and peer only (platform/systemd/platform-backup.service): no password to leak.
psql_root -c "ALTER ROLE backup PASSWORD NULL"

for name in $apps bus; do
    ensure_role "$name" baldosa
    ensure_role "${name}_staging" baldosa_staging
done
# shellcheck source=platform/postgres/platform-db.sh
source "$(dirname "$0")/platform-db.sh"
# shellcheck disable=SC2086
ensure_platform_db baldosa "" $apps
# shellcheck disable=SC2086
ensure_platform_db baldosa_staging _staging $apps
psql_root -c "GRANT CONNECT ON DATABASE baldosa TO backup"

# The one process (OS user baldosa) as each app's role (ADR-0040).
"$(dirname "$0")/peer-map.sh" --apps "$apps"

# Development databases next to production and staging (ADR-0032).
"$(dirname "$0")/dev-dbs.sh" --apps "$apps"
# The owner's own login across every database, VPN only (ADR-0032 §6).
"$(dirname "$0")/owner-role.sh"

log "done. New credentials, if any, were appended to $creds"
