#!/usr/bin/env bash
# Installs what runs on the VM (ADR-0019, ADR-0033, platform/docs/runbooks/deploy.md). Run as root on the VM; the
# deploy workflow copies a checkout's platform/ and landing/ plus the release tarballs to
# /opt/platform/src over SSH and calls it. On the VM it is also the command `platform` (setup.sh links
# /usr/local/sbin/platform here), e.g. `platform status`, `platform run tiles admin world`.
#
#   deploy.sh config <repo dir> [--releases-follow]
#                                   gateway (Caddy), tunnel ingress, systemd units, the production
#                                   configuration (/etc/baldosa/production.toml), backup scripts; reloads
#                                   only what changed. With --releases-follow (the deploy workflow, which
#                                   releases the binary next) apps are not restarted here: they restart
#                                   with the new binary, never the old binary under a new configuration
#   deploy.sh release baldosa <id> <tarball> [app…]
#                                   unpack the binary, check each app's configuration with it, point
#                                   `current` at it, enable and restart baldosa@<app> for each app named and
#                                   each one already enabled, check health; a failed check points
#                                   `current` back and restarts them all again
#   deploy.sh release <web> <id> <tarball>
#                                   the same for a static site (tiles-web, finexito-web, cms-web,
#                                   store-web, admin-web, landing)
#   deploy.sh rollback <baldosa|web> point `current` at the previous release and restart
#   deploy.sh messaging-link        fill in the secrets messaging shares with identity, the CMS, tiles and
#                                   the store (and its unsubscribe secret) where missing; never changes a
#                                   value that is set
#   deploy.sh run <app> <args…>     one of the app's commands, as its service user with its unit's
#                                   configuration (e.g. run tiles admin publish --all)
#   deploy.sh smoke                 check every app through the gateway
#   deploy.sh status                current release of each, service states
#
# Apps of the binary (each its own unit, OS user, database role and database, all named after it):
# identity, tiles, finexito, cms, store, messaging. Secrets: /etc/baldosa/secrets/<app>.toml (mode 640,
# root:<app>, flat dotted keys; platform/config/secrets.example.toml). Releases live in
# <root>/releases/<id> (id = commit sha); the newest five are kept.
set -euo pipefail

[[ $EUID -eq 0 ]] || { echo "run as root" >&2; exit 1; }
log() { printf 'deploy: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

keep_releases=5
gateway=http://127.0.0.1:8000
public_host=ehsandar.dev
apps=(identity tiles finexito cms store messaging) # start order
bin_root=/opt/baldosa
config_dir=/etc/baldosa
secrets_dir=/etc/baldosa/secrets

app_known() { local a; for a in "${apps[@]}"; do [[ "$a" == "$1" ]] && return 0; done; return 1; }
app_unit() { echo "baldosa@$1.service"; }
app_config() { echo "$config_dir/production.toml:$secrets_dir/$1.toml"; }
app_health() {
    case "$1" in
        identity) echo http://127.0.0.1:8081/auth/readyz ;;
        tiles) echo http://127.0.0.1:8080/readyz ;;
        finexito) echo http://127.0.0.1:8083/healthz ;;
        cms) echo http://127.0.0.1:8084/healthz ;;
        store) echo http://127.0.0.1:8085/healthz ;;
        messaging) echo http://127.0.0.1:8088/healthz ;;
    esac
}
app_enabled() { systemctl is-enabled -q "$(app_unit "$1")" 2>/dev/null; }

# release → root dir (the binary, or a static site)
release_root() {
    case "$1" in
        baldosa) echo "$bin_root" ;;
        tiles-web) echo /srv/www/tiles ;;
        finexito-web) echo /srv/www/finexito ;;
        cms-web) echo /srv/www/cms ;;
        store-web) echo /srv/www/store ;;
        admin-web) echo /srv/www/admin ;;
        landing) echo /srv/www/landing ;;
        *) die "unknown release '$1' (baldosa | tiles-web | finexito-web | cms-web | store-web | admin-web | landing)" ;;
    esac
}

# install SRC DST MODE: copies when different; exit 0 if it changed something.
install_changed() {
    if [[ -f "$2" ]] && cmp -s "$1" "$2"; then return 1; fi
    install -D -m "$3" "$1" "$2"
    log "installed $2"
}

wait_http() { # url [host header] [seconds]
    local url="$1" host="${2:-}" secs="${3:-60}" i
    for ((i = 0; i < secs; i += 2)); do
        if curl -fs -o /dev/null --max-time 3 ${host:+-H "Host: $host"} "$url"; then return 0; fi
        sleep 2
    done
    return 1
}

new_secret() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }

# --- secrets files: flat `dotted.key = "value"` lines ----------------------------------------------
secrets_file() { # app → its path; creates it (640 root:app) when missing
    local f="$secrets_dir/$1.toml"
    install -d -m 755 "$config_dir"
    install -d -m 751 "$secrets_dir"
    if [[ ! -e "$f" ]]; then
        printf '# Secrets of %s (platform/config/secrets.example.toml). Flat dotted keys only.\n' "$1" >"$f"
        log "created $f"
    fi
    chown "root:$1" "$f"
    chmod 640 "$f"
    echo "$f"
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

# --- one-off: one binary (ADR-0033) ---------------------------------------------------------------
# Moves a VM from a binary and unit per app (identity, baldosa-api, finexito, cms, store, messaging;
# /etc/<app>/env; the `baldosa` database) to baldosa@<app> units, TOML secrets and the `tiles` database.
# Every step checks whether it is still needed, so it is safe on every deploy; delete it once every VM
# has run it (platform/docs/runbooks/deploy.md "One binary").
one_binary_migration() {
    local unit app env key value toml line prefix db new backup=""

    # 1. The old units: stopped and removed (downtime until the release starts the new ones).
    local removed=0
    for unit in identity baldosa-api finexito cms store messaging; do
        if [[ -e "/etc/systemd/system/$unit.service" ]]; then
            systemctl disable -q --now "$unit.service" 2>/dev/null || true
            rm -f "/etc/systemd/system/$unit.service"
            log "one binary: removed $unit.service"
            removed=1
        fi
    done
    [[ "$removed" == 1 ]] && systemctl daemon-reload

    # 2. Baldosa's code is `tiles`: its OS user, database role and databases too.
    if id baldosa >/dev/null 2>&1 && ! id tiles >/dev/null 2>&1; then
        usermod -l tiles baldosa
        groupmod -n tiles baldosa
        log "one binary: OS user baldosa renamed to tiles"
    fi
    for db in baldosa baldosa_staging; do
        new="tiles${db#baldosa}"
        if [[ -n "$(sudo -u postgres psql -Atc "SELECT 1 FROM pg_database WHERE datname = '$db'")" &&
            -z "$(sudo -u postgres psql -Atc "SELECT 1 FROM pg_database WHERE datname = '$new'")" ]]; then
            sudo -u postgres psql -q -v ON_ERROR_STOP=1 \
                -c "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '$db'" \
                -c "ALTER DATABASE $db RENAME TO $new" \
                -c "ALTER ROLE $db RENAME TO $new" >/dev/null
            log "one binary: database and role $db renamed to $new"
        fi
    done
    if [[ -f /root/platform-db-credentials ]] && grep -qE '://baldosa(_staging)?:' /root/platform-db-credentials; then
        sed -i -E 's#://baldosa(_staging)?:#://tiles\1:#; s#(:5432/)baldosa(_staging)?$#\1tiles\2#' /root/platform-db-credentials
        log "one binary: /root/platform-db-credentials names tiles"
    fi
    if [[ -f /etc/platform/backup.env ]] && grep -qE '^BACKUP_DATABASES=.*\bbaldosa\b' /etc/platform/backup.env; then
        sed -i -E '/^BACKUP_DATABASES=/ s/\bbaldosa\b/tiles/' /etc/platform/backup.env
        log "one binary: the backup names tiles"
    fi

    # 3. Secrets: /etc/<app>/env → /etc/baldosa/secrets/<app>.toml. The env files are backed up to
    #    /root/env-backup-<time>/ first, then removed. Empty values are left out.
    for app in "${apps[@]}"; do
        env="/etc/$app/env"
        prefix="${app^^}_"
        if [[ "$app" == tiles ]]; then env=/etc/baldosa/env; prefix=BALDOSA_; fi
        [[ -f "$env" ]] || continue
        id "$app" >/dev/null 2>&1 || die "one binary: no OS user $app"
        if [[ -z "$backup" ]]; then
            backup="/root/env-backup-$(date -u +%Y%m%d%H%M%S)"
            install -d -m 700 "$backup"
        fi
        install -m 600 "$env" "$backup/$app.env"
        toml="$(secrets_file "$app")"
        while IFS= read -r line || [[ -n "$line" ]]; do
            [[ -z "$line" || "$line" == \#* || "$line" != *=* ]] && continue
            key="${line%%=*}"
            value="${line#*=}"
            [[ "$key" == "$prefix"* && -n "$value" ]] || continue
            value="${value#\"}"
            value="${value%\"}"
            key="$app.$(printf '%s' "${key#"$prefix"}" | tr '[:upper:]' '[:lower:]' | sed 's/__/./g')"
            [[ -n "$(toml_value "$toml" "$key")" ]] && continue
            if [[ "$key" == tiles.auth.admin_emails ]]; then
                local list="" e
                local -a emails=()
                IFS=, read -ra emails <<<"$value"
                for e in "${emails[@]}"; do
                    e="${e// /}"
                    [[ -n "$e" ]] && list+="${list:+, }\"$(toml_escape "$e")\""
                done
                printf '%s = [%s]\n' "$key" "$list" >>"$toml"
            else
                printf '%s = "%s"\n' "$key" "$(toml_escape "$value")" >>"$toml"
            fi
        done <"$env"
        rm -f "$env"
        [[ "$app" == tiles ]] || rmdir "$(dirname "$env")" 2>/dev/null || true
        log "one binary: $env → $toml (backup in $backup)"
    done

    # 4. Releases: the old binaries go (Baldosa's was also called `baldosa`, in this same directory:
    #    never a rollback target); tiles' web build moves to /srv/www/tiles.
    for app in identity finexito cms store messaging; do
        if [[ -d "/opt/$app" ]]; then
            rm -rf "/opt/$app"
            log "one binary: removed /opt/$app"
        fi
    done
    if [[ -d "$bin_root" && ! -e "$bin_root/.one-binary" ]]; then
        rm -rf "$bin_root"
        log "one binary: removed the old $bin_root"
    fi
    install -d -m 755 "$bin_root/releases"
    touch "$bin_root/.one-binary"
    if [[ -d /srv/www/baldosa && ! -e /srv/www/tiles ]]; then
        mv /srv/www/baldosa /srv/www/tiles
        log "one binary: /srv/www/baldosa → /srv/www/tiles"
    fi
}

# --- config ---------------------------------------------------------------------------------------
config() {
    local repo="${1:?usage: deploy.sh config <repo dir> [--releases-follow]}" p="$1/platform" changed=0 f
    local releases_follow=0
    [[ "${2:-}" == "--releases-follow" ]] && releases_follow=1

    one_binary_migration

    # Service users (peer authentication: each OS user is its database role) and their secrets files.
    # setup.sh makes them too; here so a new app needs no manual step.
    local user
    for user in "${apps[@]}"; do
        if ! id "$user" >/dev/null 2>&1; then
            useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$user"
            log "created system user $user"
        fi
        secrets_file "$user" >/dev/null
    done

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

    # Units and drop-ins.
    local changed_units=0 d
    for f in "$p"/systemd/*.service "$p"/systemd/*.timer; do
        install_changed "$f" "/etc/systemd/system/$(basename "$f")" 644 && changed_units=1
    done
    for d in "$p"/systemd/*.service.d; do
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

    # Enabled apps pick up a changed configuration or unit. When a release follows, it restarts them.
    if [[ "$releases_follow" == 1 ]]; then
        [[ "$changed" == 1 ]] && log "configuration changed: apps restart with the release"
        return 0
    fi
    [[ -e "$bin_root/current" ]] || return 0
    local app unit
    for app in "${apps[@]}"; do
        app_enabled "$app" || continue
        unit="$(app_unit "$app")"
        if ! systemctl is-active -q "$unit" || [[ "$changed" == 1 ]]; then
            check_config "$bin_root/current/baldosa" "$app"
            systemctl restart "$unit"
            wait_http "$(app_health "$app")" || die "$unit is not healthy after a restart"
        fi
    done
}

# --- the messaging link (ADR-0030) ----------------------------------------------------------------
# Messaging reads people from identity (identity's apps.messaging.service_secret), receives identity's
# user events (subscribers.messaging) and the CMS's message copy (the CMS's apps.messaging), takes message
# requests from tiles and the store (its apps.baldosa, apps.store; their messaging.secret), each signed
# with a secret both sides hold, and signs its unsubscribe links. This fills in whatever of that is
# missing in /etc/baldosa/secrets/*.toml and never changes a value that is set. The deploy workflow runs
# it before the release once vars.MESSAGING_ENABLED is true, so the apps restart with the secrets.
messaging_link() {
    local messaging pair ours other theirs file secret
    messaging="$(secrets_file messaging)"
    # messaging's key : the other app : the other app's key
    for pair in \
        "messaging.identity.service_secret:identity:identity.apps.messaging.service_secret" \
        "messaging.identity.events_secret:identity:identity.subscribers.messaging.secret" \
        "messaging.cms.secret:cms:cms.apps.messaging.secret" \
        "messaging.apps.baldosa.secret:tiles:tiles.messaging.secret" \
        "messaging.apps.store.secret:store:store.messaging.secret"; do
        IFS=: read -r ours other theirs <<<"$pair"
        file="$(secrets_file "$other")"
        secret="$(toml_value "$messaging" "$ours")"
        [[ -n "$secret" ]] || secret="$(toml_value "$file" "$theirs")"
        [[ -n "$secret" ]] || secret="$(new_secret)"
        toml_fill "$messaging" "$ours" "$secret" && log "messaging link: $ours set"
        toml_fill "$file" "$theirs" "$secret" && log "messaging link: $theirs set"
        [[ "$(toml_value "$messaging" "$ours")" == "$(toml_value "$file" "$theirs")" ]] \
            || log "warning: $ours and $theirs differ: that link will refuse requests until they match"
    done
    toml_fill "$messaging" messaging.unsubscribe.secret "$(new_secret)" && log "messaging link: messaging.unsubscribe.secret set"
    [[ -n "$(toml_value "$messaging" messaging.connectors.resend.api_key)" ]] \
        || log "note: no messaging.connectors.resend.api_key in $messaging: email is off, inbox only"
}

# --- releases -------------------------------------------------------------------------------------
point_current() { # root id
    ln -sfn "releases/$2" "$1/current.next"
    mv -T "$1/current.next" "$1/current"
}

check_config() { # binary app: the app's configuration as its unit loads it
    BALDOSA_CONFIG="$(app_config "$2")" "$1" check "$2" >/dev/null \
        || die "$2's configuration does not load with $1 (above); nothing was restarted"
}

restart_and_check() { # app…
    local app unit
    for app in "$@"; do
        unit="$(app_unit "$app")"
        systemctl enable -q "$unit"
        systemctl restart "$unit"
        if ! wait_http "$(app_health "$app")"; then
            log "$unit failed its health check"
            journalctl -u "$unit" -n 40 --no-pager >&2 || true
            return 1
        fi
        log "$unit healthy"
    done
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

# The apps a binary release restarts: those named and every other one already enabled, in start order.
release_apps() {
    local app named
    for app in "${apps[@]}"; do
        for named in "$@"; do
            if [[ "$named" == "$app" ]]; then
                echo "$app"
                continue 2
            fi
        done
        if app_enabled "$app"; then echo "$app"; fi
    done
}

release() {
    local what="${1:?usage: deploy.sh release <baldosa|web> <id> <tarball> [app…]}" id="${2:?release id}" tarball="${3:?tarball}"
    shift 3
    [[ "$id" =~ ^[A-Za-z0-9._-]+$ ]] || die "odd release id '$id'"
    [[ -f "$tarball" ]] || die "no tarball at $tarball"
    local root dir previous app
    root="$(release_root "$what")"
    dir="$root/releases/$id"
    local -a restart=()
    if [[ "$what" == baldosa ]]; then
        for app in "$@"; do app_known "$app" || die "unknown app '$app' (${apps[*]})"; done
        mapfile -t restart < <(release_apps "$@")
    else
        [[ $# -eq 0 ]] || die "a web release takes no apps"
    fi

    install -d -m 755 "$root/releases"
    rm -rf "$dir.unpack"
    install -d -m 755 "$dir.unpack"
    tar -xzf "$tarball" -C "$dir.unpack" --no-same-owner
    if [[ "$what" == baldosa ]]; then
        [[ -f "$dir.unpack/baldosa" ]] || die "$tarball has no baldosa"
        chmod 755 "$dir.unpack/baldosa"
        for app in "${restart[@]}"; do
            secrets_file "$app" >/dev/null
            check_config "$dir.unpack/baldosa" "$app"
        done
    else
        [[ -f "$dir.unpack/index.html" ]] || die "$tarball has no index.html"
        find "$dir.unpack" -type d -exec chmod 755 {} + -o -type f -exec chmod 644 {} +
    fi
    chown -R root:root "$dir.unpack"
    rm -rf "$dir"
    mv "$dir.unpack" "$dir"

    previous="$(readlink "$root/current" 2>/dev/null || true)"
    if [[ "$previous" != "releases/$id" ]]; then
        printf '%s\n' "$previous" >"$root/.previous"
    fi
    point_current "$root" "$id"
    log "$what → $id${restart[*]:+ (${restart[*]})}"

    if [[ ${#restart[@]} -gt 0 ]] && ! restart_and_check "${restart[@]}"; then
        log "$what $id failed"
        if [[ -n "$previous" && "$previous" != "releases/$id" ]]; then
            point_current "$root" "${previous#releases/}"
            restart_and_check "${restart[@]}" && log "rolled back to ${previous#releases/}"
        fi
        exit 1
    fi
    prune "$root"
}

rollback() {
    local what="${1:?usage: deploy.sh rollback <baldosa|web>}" root previous current app
    root="$(release_root "$what")"
    previous="$(cat "$root/.previous" 2>/dev/null || true)"
    [[ -n "$previous" && -d "$root/$previous" ]] || die "no previous release of $what"
    current="$(readlink "$root/current")"
    point_current "$root" "${previous#releases/}"
    printf '%s\n' "$current" >"$root/.previous"
    if [[ "$what" == baldosa ]]; then
        local -a restart=()
        for app in "${apps[@]}"; do
            if app_enabled "$app"; then restart+=("$app"); fi
        done
        [[ ${#restart[@]} -eq 0 ]] || restart_and_check "${restart[@]}" || die "not healthy after the rollback"
    fi
    log "$what → ${previous#releases/}"
}

run() {
    local app="${1:?usage: deploy.sh run <identity|tiles|finexito|cms|store|messaging> <args…>}"
    shift
    app_known "$app" || die "unknown app '$app' (${apps[*]})"
    [[ -e "$bin_root/current/baldosa" ]] || die "no release of the binary yet"
    exec systemd-run --quiet --wait --pipe --collect -p "User=$app" -p "Group=$app" \
        -E "BALDOSA_CONFIG=$(app_config "$app")" "$bin_root/current/baldosa" "$app" "$@"
}

smoke() {
    local path failed=0
    local -a paths=(/auth/readyz /baldosa/api/readyz /baldosa/ /finexito/api/healthz /finexito/ /c/api/healthz /c/ /admin/ /)
    # The store and messaging are checked once they run (deploys leave them out until
    # vars.STORE_ENABLED / vars.MESSAGING_ENABLED).
    if app_enabled store; then paths+=(/store/api/healthz /store/); fi
    if app_enabled messaging; then paths+=(/messaging/api/healthz); fi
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
    local what root app
    for what in baldosa tiles-web finexito-web cms-web store-web admin-web landing; do
        root="$(release_root "$what")"
        printf '%-12s %s\n' "$what" "$(readlink "$root/current" 2>/dev/null || echo '(none)')"
    done
    local -a units=()
    for app in "${apps[@]}"; do units+=("$(app_unit "$app")"); done
    systemctl --no-pager --plain list-units --all caddy.service cloudflared.service "${units[@]}" \
        postgresql@17-main.service platform-backup.timer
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
    *) die "usage: deploy.sh config|release|rollback|messaging-link|run|smoke|status (see the header)" ;;
esac
