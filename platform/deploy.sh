#!/usr/bin/env bash
# Installs what runs on the VM (ADR-0019, ADR-0033, platform/docs/runbooks/deploy.md). Run as root on the VM; the
# deploy workflow copies a checkout's platform/ and landing/ plus the release tarballs to
# /opt/platform/src over SSH and calls it. On the VM it is also the command `platform` (setup.sh links
# /usr/local/sbin/platform here), e.g. `platform status`, `platform run tiles admin world`.
#
#   deploy.sh config <repo dir> [--releases-follow]
#                                   gateway (Caddy), tunnel ingress, systemd units, the production
#                                   configuration (/etc/baldosa/production.toml), the peer map
#                                   (platform/postgres/peer-map.sh), backup scripts; removes secrets of
#                                   links that no longer exist (obsolete_secrets); reloads only what
#                                   changed. With --releases-follow (release.sh, which releases the binary
#                                   next) baldosa.service is not restarted here: it restarts with the new
#                                   binary, never the old binary under a new configuration
#   deploy.sh release baldosa <id> <tarball>
#                                   unpack the binary, check the configuration of every app it will serve
#                                   (`baldosa check`: [serve] apps), point `current` at it, restart
#                                   baldosa.service, check each served app's health through the gateway; a
#                                   failed check points `current` back and restarts again
#   deploy.sh release <web> <id> <tarball>
#                                   the same for a static site (tiles-web, todos-web, cms-web,
#                                   store-web, admin-web, mosaic-web, scribe-web, landing)
#   deploy.sh rollback <baldosa|web> point `current` at the previous release and restart
#   deploy.sh messaging-link        fill in the secrets messaging shares with identity (and its
#                                   unsubscribe secret) where missing; never changes a value that is set
#   deploy.sh run <app> <args…>     one of the app's commands, as the user `baldosa` with the unit's
#                                   configuration (e.g. run tiles admin publish --all)
#   deploy.sh smoke                 check every served app and site through the gateway
#   deploy.sh status                current release of each, service states
#   deploy.sh one-process           one-off (ADR-0040, platform/docs/runbooks/one-process.md): stop and
#                                   disable the baldosa@<app> units and start baldosa.service instead;
#                                   puts the old units back if a served app is not healthy
#   deploy.sh one-process-rollback  one-off: back to the baldosa@<app> units that one-process stopped
#
# Every app of the binary runs in one process, baldosa.service, as the OS user `baldosa` (ADR-0040);
# which apps is `[serve] apps` in /etc/baldosa/production.toml. Each app logs in to PostgreSQL as its own
# role (named after it, owning its schema of `baldosa`) through the peer map. Secrets:
# /etc/baldosa/secrets.toml (mode 640, root:baldosa, flat dotted keys; platform/config/secrets.example.toml).
# Releases live in <root>/releases/<id> (id = commit sha); the newest five are kept.
set -euo pipefail

[[ $EUID -eq 0 ]] || { echo "run as root" >&2; exit 1; }
log() { printf 'deploy: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

keep_releases=5
gateway=http://127.0.0.1:8000
public_host=baldosa.app
service_user=baldosa
unit=baldosa.service
bin_root=/opt/baldosa
config_dir=/etc/baldosa
secrets="$config_dir/secrets.toml"
baldosa_config="$config_dir/production.toml:$secrets"
# Until the switch to one process (ADR-0040): each app's own unit and secrets file. one-process and its
# rollback use them; nothing else does.
legacy_apps=(identity tiles todos cms store messaging bus)
legacy_secrets_dir="$config_dir/secrets"
legacy_unit() { echo "baldosa@$1.service"; }
legacy_active() { # the baldosa@<app> units that are active or enabled
    local app
    for app in "${legacy_apps[@]}"; do
        if systemctl is-active -q "$(legacy_unit "$app")" 2>/dev/null \
            || systemctl is-enabled -q "$(legacy_unit "$app")" 2>/dev/null; then echo "$app"; fi
    done
}

unit_enabled() { systemctl is-enabled -q "$unit" 2>/dev/null; }
# Each app's health, through the gateway as Cloudflare would ask: /<app>/api/healthz unless it says
# otherwise here. A new app that follows the convention needs nothing.
app_health() {
    case "$1" in
        identity) echo /auth/readyz ;;
        tiles) echo /tiles/api/readyz ;;
        cms) echo /c/api/healthz ;;
        *) echo "/$1/api/healthz" ;;
    esac
}

# release → root dir (the binary, or a static site)
release_root() {
    case "$1" in
        baldosa) echo "$bin_root" ;;
        tiles-web) echo /srv/www/tiles ;;
        todos-web) echo /srv/www/todos ;;
        cms-web) echo /srv/www/cms ;;
        store-web) echo /srv/www/store ;;
        admin-web) echo /srv/www/admin ;;
        mosaic-web) echo /srv/www/mosaic ;;
        scribe-web) echo /srv/www/scribe ;;
        landing) echo /srv/www/landing ;;
        *) die "unknown release '$1' (baldosa | tiles-web | todos-web | cms-web | store-web | admin-web | mosaic-web | scribe-web | landing)" ;;
    esac
}

# install SRC DST MODE: copies when different; exit 0 if it changed something.
install_changed() {
    if [[ -f "$2" ]] && cmp -s "$1" "$2"; then return 1; fi
    install -D -m "$3" "$1" "$2"
    log "installed $2"
}

wait_http() { # url [host header] [seconds]
    # An API that answers with a web page is not there: the gateway gave the request to the app's site.
    local url="$1" host="${2:-}" secs="${3:-60}" i type
    for ((i = 0; i < secs; i += 2)); do
        if type="$(curl -fs -o /dev/null -w '%{content_type}' --max-time 3 ${host:+-H "Host: $host"} "$url")" \
            && [[ "$url" != */api/* || "$type" != text/html* ]]; then return 0; fi
        sleep 2
    done
    return 1
}

new_secret() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }

# --- the secrets file: flat `dotted.key = "value"` lines ---------------------------------------------
secrets_file() { # → its path; creates it (640 root:baldosa) when missing, from the old per-app files if any
    install -d -m 755 "$config_dir"
    if [[ ! -e "$secrets" ]]; then
        merge_legacy_secrets >"$secrets.next"
        chown "root:$service_user" "$secrets.next"
        chmod 640 "$secrets.next"
        mv "$secrets.next" "$secrets"
        log "created $secrets"
    fi
    chown "root:$service_user" "$secrets"
    chmod 640 "$secrets"
    echo "$secrets"
}
# The new file's text: a header, then each old /etc/baldosa/secrets/<app>.toml in turn (ADR-0040). Their
# keys start with the app's name, so they cannot collide; a key twice is refused. The old files stay
# for one-process-rollback.
merge_legacy_secrets() {
    local f dupes
    printf '# Secrets of every app (platform/config/secrets.example.toml, ADR-0040). Flat dotted keys only.\n'
    [[ -d "$legacy_secrets_dir" ]] || return 0
    dupes="$(cat "$legacy_secrets_dir"/*.toml 2>/dev/null | sed -nE 's/^([A-Za-z0-9_.-]+)[[:space:]]*=.*/\1/p' | sort | uniq -d)"
    [[ -z "$dupes" ]] || die "keys in more than one of $legacy_secrets_dir/*.toml: $dupes"
    for f in "$legacy_secrets_dir"/*.toml; do
        [[ -e "$f" ]] || continue
        printf '\n# ---- from %s\n' "$f"
        grep -vE '^# Secrets of [a-z]+ \(platform/config/secrets.example.toml\)' "$f" || true
    done
    printf '\n# ---- set by deploy.sh since (links between apps)\n'
}
toml_escape() { local v="${1//\\/\\\\}"; printf '%s' "${v//\"/\\\"}"; }
toml_value() { # file key → the string value of the last `key = "…"` line, or nothing
    [[ -r "$1" ]] || return 0
    local k="${2//./\\.}"
    grep -E "^$k[[:space:]]*=" "$1" | tail -n 1 | sed -E 's/^[^=]*=[[:space:]]*"(.*)"[[:space:]]*$/\1/' || true
}
toml_fill() { # file key value: sets key when it is missing or empty; never overwrites a value
    [[ -n "$(toml_value "$1" "$2")" ]] && return 1
    local k="${2//./\\.}"
    sed -i -E "/^$k[[:space:]]*=/d" "$1"
    printf '%s = "%s"\n' "$2" "$(toml_escape "$3")" >>"$1"
}
toml_drop() { # file key: removes the key's lines; fails when there were none
    local k="${2//./\\.}"
    grep -qE "^$k[[:space:]]*=" "$1" || return 1
    sed -i -E "/^$k[[:space:]]*=/d" "$1"
}

# Secrets of links that no longer exist. Each app refuses keys it does not know, so a release that drops
# a setting must not start with it still in the secrets file.
obsolete_secrets=(
    # ADR-0034: events and message requests go on the one bus, not signed HTTP.
    identity.subscribers.messaging.secret
    tiles.messaging.secret
    store.messaging.secret
    messaging.identity.events_secret
    messaging.cms.secret
    messaging.apps.baldosa.secret
    messaging.apps.store.secret
    cms.apps.messaging.secret
)
drop_obsolete_secrets() {
    local key file
    file="$(secrets_file)"
    for key in "${obsolete_secrets[@]}"; do
        toml_drop "$file" "$key" && log "removed obsolete secret $key"
    done
    return 0
}

# --- config ---------------------------------------------------------------------------------------
config() {
    local repo="${1:?usage: deploy.sh config <repo dir> [--releases-follow]}" p="$1/platform" changed=0 f
    local releases_follow=0
    [[ "${2:-}" == "--releases-follow" ]] && releases_follow=1

    # The service user and the secrets file (made from the old per-app files the first time). setup.sh
    # makes the user too; here so the switch to one process needs no manual step.
    if ! id "$service_user" >/dev/null 2>&1; then
        useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$service_user"
        log "created system user $service_user"
    fi
    secrets_file >/dev/null
    drop_obsolete_secrets
    cms_link && changed=1

    # PostgreSQL: OS user baldosa may log in as each app's role (reloads only when it changed). An app
    # without its role would stop the whole process, so check them before anything else changes.
    "$p/postgres/peer-map.sh"
    local list
    local -a configured
    list="$(configured_apps "$p/config/production.toml")"
    read -ra configured <<<"$list"
    check_roles "${configured[@]}"
    case " $list " in *" mosaic "*) mosaic_link && changed=1 ;; esac
    grep -q '^\[mosaic\.public\]' "$p/config/production.toml" && app_storage mosaic && changed=1
    case " $list " in *" scribe "*) app_storage scribe && changed=1 ;; esac

    # Gateway: validate the new files together (imports are relative) before they replace the old.
    local staged
    staged="$(mktemp -d)"
    cp "$p/caddy/Caddyfile" "$p/caddy/snippets.caddy" "$staged/"
    caddy validate --adapter caddyfile --config "$staged/Caddyfile" >/dev/null 2>&1 \
        || { caddy validate --adapter caddyfile --config "$staged/Caddyfile"; die "Caddyfile is invalid"; }
    local caddy_changed=0
    install_changed "$staged/snippets.caddy" /etc/caddy/snippets.caddy 644 && caddy_changed=1
    install_changed "$staged/Caddyfile" /etc/caddy/Caddyfile 644 && caddy_changed=1
    rm -rf "$staged"
    if ! systemctl is-active -q caddy; then
        systemctl enable -q --now caddy
    elif [[ "$caddy_changed" == 1 ]]; then
        systemctl reload caddy
        log "caddy reloaded"
    fi

    # The production configuration (no secrets in it).
    install_changed "$p/config/production.toml" "$config_dir/production.toml" 644 && changed=1

    # Units and drop-ins. Units that left Git stay on disk until a person removes them (the old
    # baldosa@.service: one-process-rollback needs it).
    local changed_units=0 d
    for f in "$p"/systemd/*.service "$p"/systemd/*.timer; do
        install_changed "$f" "/etc/systemd/system/$(basename "$f")" 644 && changed_units=1
    done
    for d in "$p"/systemd/*.service.d; do
        [[ -d "$d" ]] || continue
        for f in "$d"/*.conf; do
            install_changed "$f" "/etc/systemd/system/$(basename "$d")/$(basename "$f")" 644 && changed_units=1
        done
    done
    if [[ "$changed_units" == 1 ]]; then
        systemctl daemon-reload
        changed=1
    fi

    # Backup scripts and timer.
    for f in "$p"/backup/*.sh; do
        install_changed "$f" "/opt/platform/backup/$(basename "$f")" 755 || true
    done
    systemctl enable -q --now platform-backup.timer

    # Tunnel.
    local tunnel_changed=0
    install_changed "$p/cloudflared/config.yml" /etc/cloudflared/config.yml 644 && tunnel_changed=1
    if ! systemctl is-active -q cloudflared || [[ "$tunnel_changed" == 1 || "$changed_units" == 1 ]]; then
        systemctl enable -q cloudflared
        systemctl restart cloudflared
        log "cloudflared (re)started"
    fi

    # The process picks up a changed configuration or unit. When a release follows, it restarts it.
    if [[ "$releases_follow" == 1 ]]; then
        [[ "$changed" == 1 ]] && log "configuration changed: $unit restarts with the release"
        return 0
    fi
    [[ -e "$bin_root/current" ]] && unit_enabled || return 0
    if ! systemctl is-active -q "$unit" || [[ "$changed" == 1 ]]; then
        local -a served
        list="$(served_apps "$bin_root/current/baldosa")"
        read -ra served <<<"$list"
        restart_and_check "${served[@]}" || die "$unit is not healthy after a restart"
    fi
}

# --- links between apps (ADR-0030, ADR-0034, ADR-0035) -------------------------------------------
# A secret both sides of a link hold: fills in whichever side is missing (from the other, else a new
# one) and never changes a value that is set. Succeeds when it set something (the apps must restart).
link_secret() { # key other-key label
    local file secret set=1
    file="$(secrets_file)"
    secret="$(toml_value "$file" "$1")"
    [[ -n "$secret" ]] || secret="$(toml_value "$file" "$2")"
    [[ -n "$secret" ]] || secret="$(new_secret)"
    toml_fill "$file" "$1" "$secret" && { log "$3 link: $1 set"; set=0; }
    toml_fill "$file" "$2" "$secret" && { log "$3 link: $2 set"; set=0; }
    [[ "$(toml_value "$file" "$1")" == "$(toml_value "$file" "$2")" ]] \
        || log "warning: $1 and $2 differ: that link will refuse requests until they match"
    return "$set"
}

# The CMS finds or creates the people it shares restricted pages with (identity's apps.cms.service_secret).
# Run by every `config`, so the apps restart with it.
cms_link() {
    link_secret cms.identity.service_secret identity.apps.cms.service_secret cms
}

# mosaic opens sessions for paired devices (identity's apps.mosaic.service_secret, ADR-0049). Run by `config`
# once mosaic is in `[serve] apps`, not before: a binary without mosaic refuses its keys.
mosaic_link() {
    link_secret mosaic.identity.service_secret identity.apps.mosaic.service_secret mosaic
}

# An app that uses the platform's buckets does so with the token tiles has (ADR-0039): mosaic publishes apps in the
# public one (ADR-0050), scribe keeps recordings in the private one (ADR-0074). Run by `config`; a binary from before
# the app had `[storage]` refuses these keys. Succeeds when it set something.
app_storage() {
    local app="$1" file key value set=1
    file="$(secrets_file)"
    for key in endpoint access_key_id secret_access_key public_bucket private_bucket; do
        value="$(toml_value "$file" "tiles.storage.$key")"
        [[ -n "$value" ]] || { log "warning: no tiles.storage.$key: $app has no bucket"; continue; }
        toml_fill "$file" "$app.storage.$key" "$value" && { log "$app storage: $key set"; set=0; }
    done
    return "$set"
}

# Messaging reads people from identity (identity's apps.messaging.service_secret, a secret both sides
# hold) and signs its unsubscribe links. Identity's and the CMS's events and the apps' message requests
# come over the one bus and need no secret. This fills in whatever is missing in /etc/baldosa/secrets.toml
# and never changes a value that is set; run it before messaging joins `[serve] apps`.
messaging_link() {
    local file
    file="$(secrets_file)"
    link_secret messaging.identity.service_secret identity.apps.messaging.service_secret messaging || true
    toml_fill "$file" messaging.unsubscribe.secret "$(new_secret)" && log "messaging link: messaging.unsubscribe.secret set"
    [[ -n "$(toml_value "$file" messaging.connectors.resend.api_key)" ]] \
        || log "note: no messaging.connectors.resend.api_key in $file: email is off, inbox only"
}

# --- releases -------------------------------------------------------------------------------------
point_current() { # root id
    ln -sfn "releases/$2" "$1/current.next"
    mv -T "$1/current.next" "$1/current"
}

# The apps a binary will serve under the unit's configuration, on one line, once their configuration
# loads with it (`baldosa check`: `[serve] apps`, else every app compiled in). Callers assign it first
# (`list="$(served_apps …)"`, so a failure stops the script) and then split it.
served_apps() { # binary
    local out
    out="$(BALDOSA_CONFIG="$baldosa_config" "$1" check)" \
        || die "the configuration does not load with $1 (above); nothing was restarted"
    sed -n 's/: configuration ok$//p' <<<"$out" | tr '\n' ' '
}

configured_apps() { # production.toml → its [serve] apps, on one line
    sed -nE 's/^apps[[:space:]]*=[[:space:]]*\[(.*)\].*/\1/p' "$1" | tr -d '",' | tr -s ' '
}

check_health() { # app…: each through the gateway; stops at the first that fails (one process: one is enough)
    local app path
    for app in "$@"; do
        path="$(app_health "$app")"
        if ! wait_http "$gateway$path" "$public_host" 60; then
            log "$app failed its health check ($path)"
            return 1
        fi
        log "$app healthy ($path)"
    done
}

restart_and_check() { # served app…
    [[ $# -gt 0 ]] || die "no apps to serve: [serve] apps in $config_dir/production.toml"
    systemctl enable -q "$unit"
    systemctl restart "$unit"
    if ! check_health "$@"; then
        journalctl -u "$unit" -n 60 --no-pager >&2 || true
        return 1
    fi
    log "$unit healthy: $*"
}

prune() { # root
    local root="$1" current previous r
    current="$(readlink "$root/current" 2>/dev/null || true)"
    previous="$(cat "$root/.previous" 2>/dev/null || true)"
    # shellcheck disable=SC2012
    ls -1t "$root/releases" | tail -n +$((keep_releases + 1)) | while read -r r; do
        [[ "releases/$r" == "$current" || "releases/$r" == "$previous" ]] && continue
        rm -rf "${root:?}/releases/$r"
        log "pruned $root/releases/$r"
    done
}

release() {
    local what="${1:?usage: deploy.sh release <baldosa|web> <id> <tarball>}" id="${2:?release id}" tarball="${3:?tarball}"
    shift 3
    [[ $# -eq 0 ]] || die "a release takes no apps: $unit runs [serve] apps of $config_dir/production.toml (ADR-0040)"
    [[ "$id" =~ ^[A-Za-z0-9._-]+$ ]] || die "odd release id '$id'"
    [[ -f "$tarball" ]] || die "no tarball at $tarball"
    local root dir previous previous_note list restart=0
    local -a served=()
    root="$(release_root "$what")"
    dir="$root/releases/$id"

    install -d -m 755 "$root/releases"
    rm -rf "$dir.unpack"
    install -d -m 755 "$dir.unpack"
    tar -xzf "$tarball" -C "$dir.unpack" --no-same-owner
    if [[ "$what" == baldosa ]]; then
        [[ -f "$dir.unpack/baldosa" ]] || die "$tarball has no baldosa"
        chmod 755 "$dir.unpack/baldosa"
        secrets_file >/dev/null
        list="$(served_apps "$dir.unpack/baldosa")"
        read -ra served <<<"$list"
        [[ ${#served[@]} -gt 0 ]] || die "no apps to serve: [serve] apps in $config_dir/production.toml"
        restart=1
        # Before the switch to one process the old units keep running; one-process starts the new one.
        if [[ -n "$(legacy_active)" ]]; then
            log "the baldosa@<app> units still run: installing only; \`deploy.sh one-process\` switches over"
            restart=0
        fi
    else
        # Its front page: the landing release has no page at /, which is the wall (platform/caddy/Caddyfile).
        local entry=index.html
        [[ "$what" != landing ]] || entry=apps/index.html
        [[ -f "$dir.unpack/$entry" ]] || die "$tarball has no $entry"
        find "$dir.unpack" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
    fi
    chown -R root:root "$dir.unpack"
    rm -rf "$dir"
    mv "$dir.unpack" "$dir"

    previous="$(readlink "$root/current" 2>/dev/null || true)"
    previous_note="$(cat "$root/.previous" 2>/dev/null || true)"
    if [[ "$previous" != "releases/$id" ]]; then
        printf '%s\n' "$previous" >"$root/.previous"
    fi
    point_current "$root" "$id"
    log "$what → $id${served[*]:+ (${served[*]})}"

    if [[ "$restart" == 1 ]] && ! restart_and_check "${served[@]}"; then
        log "$what $id failed"
        if [[ -n "$previous" && "$previous" != "releases/$id" ]]; then
            point_current "$root" "${previous#releases/}"
            printf '%s\n' "$previous_note" >"$root/.previous" # `rollback` still goes one further back
            restart_and_check "${served[@]}" && log "rolled back to ${previous#releases/}"
        fi
        exit 1
    fi
    prune "$root"
}

rollback() {
    local what="${1:?usage: deploy.sh rollback <baldosa|web>}" root previous current
    root="$(release_root "$what")"
    previous="$(cat "$root/.previous" 2>/dev/null || true)"
    [[ -n "$previous" && -d "$root/$previous" ]] || die "no previous release of $what"
    current="$(readlink "$root/current")"
    if [[ "$what" == baldosa ]]; then
        # What to check is what the configuration serves; asked of the current binary, whose `check`
        # reads [serve] apps (binaries before ADR-0040 checked every compiled-in app).
        local list
        local -a served
        list="$(served_apps "$root/current/baldosa")"
        read -ra served <<<"$list"
        point_current "$root" "${previous#releases/}"
        printf '%s\n' "$current" >"$root/.previous"
        if unit_enabled; then restart_and_check "${served[@]}" || die "not healthy after the rollback"; fi
    else
        point_current "$root" "${previous#releases/}"
        printf '%s\n' "$current" >"$root/.previous"
    fi
    log "$what → ${previous#releases/}"
}

run() {
    local app="${1:?usage: deploy.sh run <app> <args…>}"
    shift
    [[ -e "$bin_root/current/baldosa" ]] || die "no release of the binary yet"
    exec systemd-run --quiet --wait --pipe --collect -p "User=$service_user" -p "Group=$service_user" \
        -E "BALDOSA_CONFIG=$baldosa_config" "$bin_root/current/baldosa" "$app" "$@"
}

smoke() {
    local path failed=0 app list
    local -a served paths=(/tiles/ /todos/ /c/ /admin/ /apps/)
    [[ -e "$bin_root/current/baldosa" ]] || die "no release of the binary yet"
    list="$(served_apps "$bin_root/current/baldosa")"
    read -ra served <<<"$list"
    for app in "${served[@]}"; do
        paths+=("$(app_health "$app")")
        case "$app" in store|mosaic) paths+=("/$app/") ;; esac
    done
    for path in "${paths[@]}"; do
        if wait_http "$gateway$path" "$public_host" 30; then
            log "ok   $path"
        else
            log "FAIL $path"
            failed=1
        fi
    done
    return "$failed"
}

status() {
    local what root
    for what in baldosa tiles-web todos-web cms-web store-web admin-web mosaic-web scribe-web landing; do
        root="$(release_root "$what")"
        printf '%-12s %s\n' "$what" "$(readlink "$root/current" 2>/dev/null || echo '(none)')"
    done
    systemctl --no-pager --plain list-units --all caddy.service cloudflared.service "$unit" 'baldosa@*' \
        postgresql@17-main.service platform-backup.timer
}

# --- one-off: the switch to one process (ADR-0040, platform/docs/runbooks/one-process.md) ------------
one_process_state="$config_dir/one-process-legacy-units" # the old units one-process stopped

# Each served app's role answers to the OS user baldosa over the socket (the peer map).
check_roles() { # app…
    local app role
    for app in "$@"; do
        role="$(runuser -u "$service_user" -- psql -X -At -h /var/run/postgresql -U "$app" -d baldosa \
            -c 'SELECT current_user' 2>&1)" || die "$service_user cannot log in as $app: $role"
        [[ "$role" == "$app" ]] || die "$service_user logged in as '$role', not $app"
        log "$service_user logs in as $app"
    done
}

one_process() {
    [[ -e "$bin_root/current/baldosa" ]] || die "no release of the binary yet"
    id "$service_user" >/dev/null 2>&1 || die "no user $service_user: run \`deploy.sh config\` first"
    [[ -f /etc/systemd/system/$unit ]] || die "no $unit: run \`deploy.sh config\` first"
    secrets_file >/dev/null
    local list
    local -a served legacy
    list="$(served_apps "$bin_root/current/baldosa")"
    read -ra served <<<"$list"
    [[ ${#served[@]} -gt 0 ]] || die "no apps to serve: [serve] apps in $config_dir/production.toml"
    check_roles "${served[@]}"
    mapfile -t legacy < <(legacy_active)
    if [[ ${#legacy[@]} -gt 0 ]]; then
        printf '%s\n' "${legacy[@]}" >"$one_process_state"
        log "stopping and disabling: ${legacy[*]}"
        local app
        for app in "${legacy[@]}"; do systemctl disable -q --now "$(legacy_unit "$app")"; done
    fi
    if ! restart_and_check "${served[@]}"; then
        log "$unit is not healthy: back to the old units"
        one_process_rollback
        exit 1
    fi
    log "switched: $unit serves ${served[*]}; old users, files and units are kept for one-process-rollback"
}

one_process_rollback() {
    [[ -s "$one_process_state" ]] || die "no $one_process_state: one-process stopped no units"
    local -a legacy
    mapfile -t legacy < "$one_process_state"
    systemctl disable -q --now "$unit" || true
    local app failed=0
    for app in "${legacy[@]}"; do
        systemctl enable -q --now "$(legacy_unit "$app")" || failed=1
    done
    # Each old unit's own health, on loopback, as before the switch.
    check_health "${legacy[@]}" || failed=1
    [[ "$failed" == 0 ]] || die "not every old unit is healthy (journalctl -u 'baldosa@*')"
    log "back on the old units: ${legacy[*]}"
}

cmd="${1:-}"
[[ $# -gt 0 ]] && shift
case "$cmd" in
    config) config "$@" ;;
    release) release "$@" ;;
    rollback) rollback "$@" ;;
    messaging-link) messaging_link ;;
    run) run "$@" ;;
    smoke) smoke ;;
    status) status ;;
    one-process) one_process ;;
    one-process-rollback) one_process_rollback ;;
    *) die "usage: deploy.sh config|release|rollback|messaging-link|run|smoke|status|one-process|one-process-rollback (see the header)" ;;
esac
