#!/usr/bin/env bash
# Gives one new app its role and schema on the running production server, without setup-host.sh's restart of
# PostgreSQL. Idempotent. Run it on the VM before the app joins `[serve] apps` (platform/docs/runbooks/platform.md §5):
#
#   sudo /opt/platform/src/platform/postgres/add-app.sh <app>
#
# Creates the roles `<app>` and `<app>_staging` and their schemas in `baldosa` and `baldosa_staging`
# (platform-db.sh), and makes the owner a member of them. The roles have no password: baldosa.service logs in
# over the socket through the peer map, which `deploy.sh config` keeps up to date (peer-map.sh). The app's
# name must also be in `apps` of the scripts in this folder.
set -euo pipefail

app="${1:?usage: add-app.sh <app>}"
[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }
[[ "$app" =~ ^[a-z][a-z0-9_]{0,40}$ ]] || { echo "odd app name '$app'" >&2; exit 2; }
here="$(cd "$(dirname "$0")" && pwd)"

log() { printf 'add-app: %s\n' "$*" >&2; }
psql_root() { sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 "$@"; }

for role in "$app" "${app}_staging"; do
    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$role'")" ]]; then
        psql_root -c "CREATE ROLE \"$role\" LOGIN"
        log "created role $role"
    fi
done
# shellcheck source=platform/postgres/platform-db.sh
source "$here/platform-db.sh"
ensure_platform_db baldosa "" "$app"
ensure_platform_db baldosa_staging _staging "$app"
"$here/owner-role.sh"
log "done: $app"
