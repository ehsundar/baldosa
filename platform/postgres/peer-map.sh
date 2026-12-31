#!/usr/bin/env bash
# The peer map that lets the one `baldosa` process log in as each app's own role (ADR-0040). Idempotent:
# safe to re-run; run by setup-host.sh, by the one-off switch-over (platform/docs/runbooks/one-process.md)
# and after adding an app to production.
#
#   sudo platform/postgres/peer-map.sh [--apps "identity tiles todos cms store messaging"]
#
# What it does:
#   - writes pg_ident.conf with one map, `baldosa`:
#       * every OS user may log in as the role of its own name (what `peer` without a map does: the
#         `backup` service, and the per-app users of the old units while they exist);
#       * OS user `baldosa` (baldosa.service) may log in as each app's production role and the bus's,
#         and as nothing else;
#   - makes the socket's peer rule for the platform's databases use that map (`peer map=baldosa`);
#   - checks both files with PostgreSQL's own views before it reloads, and puts the old files back if
#     either has an error. It reloads PostgreSQL; it never restarts it, and never touches a role.
# Each app's role and schema are made by platform-db.sh (setup-host.sh). Development is not affected: it
# uses its own container, over TCP, with passwords (dev-local.sh).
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
conf_dir="/etc/postgresql/$pg_version/main"
hba="$conf_dir/pg_hba.conf"
ident="$conf_dir/pg_ident.conf"
os_user=baldosa
map=baldosa

log() { printf 'peer-map: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }
psql_root() { sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 "$@"; }
valid_name() { [[ "$1" =~ ^[a-z][a-z0-9_]{0,40}$ ]]; }

[[ -f "$hba" ]] || die "no $hba (run setup-host.sh first)"

backup="$(mktemp -d)"
trap 'rm -rf "$backup"' EXIT
cp -p "$hba" "$backup/pg_hba.conf"
[[ -f "$ident" ]] && cp -p "$ident" "$backup/pg_ident.conf"

{
    printf '%s\n' \
        "# Managed by platform/postgres/peer-map.sh (ADR-0040). One map, \`$map\`, used by the socket's peer rule" \
        "# for the platform's databases (pg_hba.conf)." \
        "# MAPNAME  SYSTEM-USERNAME  PG-USERNAME" \
        "# Every OS user as the role of its own name, as peer without a map." \
        "$map    /^(.*)\$          \\1" \
        "# The one process, baldosa.service, as each app's role."
    for name in $apps bus; do
        valid_name "$name" || die "refusing odd name '$name'"
        printf '%-9s %-16s %s\n' "$map" "$os_user" "$name"
    done
} >"$backup/pg_ident.conf.new"

# The socket rule for the platform's databases: peer, through the map.
sed -E "s/^(local[[:space:]]+baldosa,baldosa_staging[[:space:]]+all[[:space:]]+peer)[[:space:]]*\$/\\1 map=$map/" \
    "$hba" >"$backup/pg_hba.conf.new"
grep -qE "^local[[:space:]]+baldosa,baldosa_staging[[:space:]]+all[[:space:]]+peer map=$map[[:space:]]*\$" "$backup/pg_hba.conf.new" \
    || die "no 'local baldosa,baldosa_staging all peer' rule in $hba to put the map on"

if cmp -s "$backup/pg_hba.conf.new" "$hba" && [[ -f "$ident" ]] && cmp -s "$backup/pg_ident.conf.new" "$ident"; then
    log "unchanged: OS user $os_user may log in as: $(echo $apps bus)"
    exit 0
fi
install -m 640 -o postgres -g postgres "$backup/pg_ident.conf.new" "$ident"
cat "$backup/pg_hba.conf.new" >"$hba" # keeps the file's owner and mode

# PostgreSQL reads both files as the views below show them; refuse to reload into an error.
errors="$(psql_root -At -c "SELECT 'pg_hba.conf line ' || line_number || ': ' || error FROM pg_hba_file_rules WHERE error IS NOT NULL
    UNION ALL SELECT 'pg_ident.conf line ' || line_number || ': ' || error FROM pg_ident_file_mappings WHERE error IS NOT NULL")"
if [[ -n "$errors" ]]; then
    cp -p "$backup/pg_hba.conf" "$hba"
    if [[ -f "$backup/pg_ident.conf" ]]; then cp -p "$backup/pg_ident.conf" "$ident"; else rm -f "$ident"; fi
    printf '%s\n' "$errors" >&2
    die "the new files have errors (above); the old ones are back and PostgreSQL was not reloaded"
fi
psql_root -c "SELECT pg_reload_conf()" >/dev/null
log "OS user $os_user may log in as: $(echo $apps bus)"
