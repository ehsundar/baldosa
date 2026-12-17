#!/usr/bin/env bash
# Installs what runs on the VM (ADR-0019, docs/runbooks/deploy.md). Run as root on the VM; the deploy
# workflow copies a checkout's platform/ and landing/ plus the release tarballs to
# /opt/platform/src over SSH and calls it. On the VM it is also the command `platform` (setup.sh links
# /usr/local/sbin/platform here), e.g. `platform status`, `platform run baldosa-api admin world`.
#
#   deploy.sh config <repo dir> [--releases-follow]
#                                           gateway (Caddy), tunnel ingress, systemd units, backup
#                                           scripts; reloads only what changed. With --releases-follow
#                                           (the deploy workflow, which releases every app next) changed
#                                           units are only reloaded: each app restarts with its new
#                                           binary, never the old binary under a new unit
#   deploy.sh release <app> <id> <tarball>  unpack a release, point `current` at it, restart, check;
#                                           a failed check points `current` back and restarts again
#   deploy.sh rollback <app>                point `current` at the previous release and restart
#   deploy.sh messaging-link                fill in the secrets messaging shares with identity, the
#                                           CMS, Baldosa and the store (and its unsubscribe secret) where
#                                           missing; never changes a value that is set
#   deploy.sh run <app> <args…>             run the app's binary once, as its service user with its
#                                           unit's environment (e.g. run baldosa-api admin publish --all)
#   deploy.sh smoke                         check every app through the gateway
#   deploy.sh status                        current release of each app, service states
#
# Apps: identity, baldosa-api, finexito-api, cms-api, store-api, messaging-api (native binaries), baldosa-web, finexito-web, cms-web, store-web, admin-web, landing (static
# directories served by Caddy). A binary tarball holds the one executable; a web tarball holds the build's files at its root.
# Releases live in <root>/releases/<id> (id = commit sha); the newest five are kept.
set -euo pipefail

[[ $EUID -eq 0 ]] || { echo "run as root" >&2; exit 1; }
log() { printf 'deploy: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

keep_releases=5
gateway=http://127.0.0.1:8000
public_host=ehsandar.dev

# app → root dir, executable (empty for static), unit, health URL
app_root() {
    case "$1" in
        identity) echo /opt/identity ;;
        baldosa-api) echo /opt/baldosa ;;
        baldosa-web) echo /srv/www/baldosa ;;
        finexito-api) echo /opt/finexito ;;
        finexito-web) echo /srv/www/finexito ;;
        cms-api) echo /opt/cms ;;
        cms-web) echo /srv/www/cms ;;
        store-api) echo /opt/store ;;
        store-web) echo /srv/www/store ;;
        messaging-api) echo /opt/messaging ;;
        admin-web) echo /srv/www/admin ;;
        landing) echo /srv/www/landing ;;
        *) die "unknown app '$1' (identity | baldosa-api | baldosa-web | finexito-api | finexito-web | cms-api | cms-web | store-api | store-web | messaging-api | admin-web | landing)" ;;
    esac
}
app_bin() {
    case "$1" in identity) echo identity ;; baldosa-api) echo baldosa ;; finexito-api) echo finexito ;; cms-api) echo cms ;; store-api) echo store ;; messaging-api) echo messaging ;; *) echo "" ;; esac
}
app_unit() {
    case "$1" in identity) echo identity ;; baldosa-api) echo baldosa-api ;; finexito-api) echo finexito ;; cms-api) echo cms ;; store-api) echo store ;; messaging-api) echo messaging ;; *) echo "" ;; esac
}
app_health() {
    case "$1" in
        identity) echo http://127.0.0.1:8081/auth/readyz ;;
        baldosa-api) echo http://127.0.0.1:8080/readyz ;;
        finexito-api) echo http://127.0.0.1:8083/healthz ;;
        cms-api) echo http://127.0.0.1:8084/healthz ;;
        store-api) echo http://127.0.0.1:8085/healthz ;;
        messaging-api) echo http://127.0.0.1:8088/healthz ;;
        *) echo "" ;;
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

# --- config ---------------------------------------------------------------------------------------
config() {
    local repo="${1:?usage: deploy.sh config <repo dir> [--releases-follow]}" p="$1/platform" changed_units=0 f
    local releases_follow=0
    [[ "${2:-}" == "--releases-follow" ]] && releases_follow=1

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

    # Service users (peer authentication: each OS user is its database role). setup.sh makes them too;
    # here so a new app needs no manual step.
    local user
    for user in identity baldosa finexito cms store messaging; do
        if ! id "$user" >/dev/null 2>&1; then
            useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$user"
            log "created system user $user"
        fi
    done

    # One-off (ADR-0029): remove this call and cms_link_setup once every VM has run it.
    cms_link_setup

    # Units.
    for f in "$p"/systemd/*.service "$p"/systemd/*.timer; do
        install_changed "$f" "/etc/systemd/system/$(basename "$f")" 644 && changed_units=1
    done
    [[ "$changed_units" == 1 ]] && systemctl daemon-reload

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

    # Native services pick up changed units; they start once they have a release. When releases follow,
    # each release restarts its app (a unit may set something only the new binary understands).
    if [[ "$releases_follow" == 1 ]]; then
        [[ "$changed_units" == 1 ]] && log "units changed: apps restart with their releases"
        return 0
    fi
    local app unit
    for app in identity baldosa-api finexito-api cms-api store-api messaging-api; do
        unit="$(app_unit "$app")"
        if [[ -e "$(app_root "$app")/current" ]]; then
            systemctl enable -q "$unit"
            if ! systemctl is-active -q "$unit" || [[ "$changed_units" == 1 ]]; then
                systemctl restart "$unit"
                wait_http "$(app_health "$app")" || die "$unit is not healthy after a restart"
            fi
        fi
    done
}

# --- one-off: the CMS link (ADR-0029) --------------------------------------------------------------
# Content comes from the CMS: it stores pictures in Baldosa's buckets (under cms/, with Baldosa's R2
# token) and signs what it exchanges with Baldosa and Finexito with a secret shared with each. This
# fills in whatever of that is missing in /etc/{cms,baldosa,finexito}/env and never changes a value
# that is set, so it is safe on every deploy. Once every VM has run it, delete this function and its
# call in config() (docs/runbooks/deploy.md "First deploy of ADR-0029").
env_value() { # file key → the value of the last `key=` line, or nothing
    [[ -r "$1" ]] || return 0
    grep -E "^$2=" "$1" | tail -n 1 | cut -d= -f2- || true
}
env_fill() { # file key value: sets key when it is missing or empty; never overwrites a value
    [[ -n "$(env_value "$1" "$2")" ]] && return 1
    if grep -qE "^$2=" "$1"; then
        sed -i -E "s|^$2=.*$|$2=$3|" "$1"
    else
        printf '%s=%s\n' "$2" "$3" >>"$1"
    fi
}
new_secret() { od -An -N32 -tx1 /dev/urandom | tr -d ' \n'; }
cms_link_setup() {
    local cms=/etc/cms/env baldosa=/etc/baldosa/env finexito=/etc/finexito/env f key value secret
    for f in "$cms" "$finexito"; do
        install -d -m 755 "$(dirname "$f")"
        [[ -e "$f" ]] || install -m 600 /dev/null "$f"
    done
    if [[ ! -r "$baldosa" ]]; then
        log "cms link: no $baldosa yet; skipping (the CMS runs without pictures until it exists)"
        return 0
    fi
    for key in ENDPOINT ACCESS_KEY_ID SECRET_ACCESS_KEY PUBLIC_BUCKET PRIVATE_BUCKET; do
        value="$(env_value "$baldosa" "BALDOSA_STORAGE__$key")"
        [[ -n "$value" ]] && env_fill "$cms" "CMS_STORAGE__$key" "$value" && log "cms link: storage $key copied from Baldosa"
    done
    # app (lower case), the app's env file, the app's key for the secret
    local pair app file app_key
    for pair in "baldosa:$baldosa:BALDOSA_CMS__SECRET" "finexito:$finexito:FINEXITO_CMS__SECRET"; do
        IFS=: read -r app file app_key <<<"$pair"
        key="CMS_APPS__${app^^}__SECRET"
        secret="$(env_value "$cms" "$key")"
        [[ -n "$secret" ]] || secret="$(env_value "$file" "$app_key")"
        [[ -n "$secret" ]] || secret="$(new_secret)"
        env_fill "$cms" "$key" "$secret" && log "cms link: $key set"
        env_fill "$file" "$app_key" "$secret" && log "cms link: $app_key set"
        [[ "$(env_value "$cms" "$key")" == "$(env_value "$file" "$app_key")" ]] \
            || log "warning: $key and $app_key differ: $app's content link will refuse requests until they match"
    done
    chmod 600 "$cms" "$finexito" "$baldosa"
}

# --- the messaging link (ADR-0030) ----------------------------------------------------------------
# Messaging reads people from identity (identity's [apps.messaging] service_secret), receives identity's
# user events ([subscribers.messaging]) and the CMS's message copy (the CMS's [apps.messaging]), takes
# message requests from Baldosa and the store (its [apps.baldosa], [apps.store]; their [messaging]), each
# signed with a secret both sides hold, and signs its unsubscribe links. This fills in whatever of that
# is missing in /etc/{messaging,identity,cms,baldosa,store}/env and never changes a value that is set. The
# deploy workflow runs it before releasing the apps once vars.MESSAGING_ENABLED is true, so they restart
# with the secrets (before that, identity keeps its events and Baldosa and the store ask for nothing: their
# development secret switches the link off in production).
messaging_link() {
    local messaging=/etc/messaging/env f pair ours theirs file secret
    for f in "$messaging" /etc/identity/env /etc/cms/env /etc/baldosa/env /etc/store/env; do
        install -d -m 755 "$(dirname "$f")"
        [[ -e "$f" ]] || install -m 600 /dev/null "$f"
    done
    # messaging's key : the other side's env file : the other side's key
    for pair in \
        "MESSAGING_IDENTITY__SERVICE_SECRET:/etc/identity/env:IDENTITY_APPS__MESSAGING__SERVICE_SECRET" \
        "MESSAGING_IDENTITY__EVENTS_SECRET:/etc/identity/env:IDENTITY_SUBSCRIBERS__MESSAGING__SECRET" \
        "MESSAGING_CMS__SECRET:/etc/cms/env:CMS_APPS__MESSAGING__SECRET" \
        "MESSAGING_APPS__BALDOSA__SECRET:/etc/baldosa/env:BALDOSA_MESSAGING__SECRET" \
        "MESSAGING_APPS__STORE__SECRET:/etc/store/env:STORE_MESSAGING__SECRET"; do
        IFS=: read -r ours file theirs <<<"$pair"
        secret="$(env_value "$messaging" "$ours")"
        [[ -n "$secret" ]] || secret="$(env_value "$file" "$theirs")"
        [[ -n "$secret" ]] || secret="$(new_secret)"
        env_fill "$messaging" "$ours" "$secret" && log "messaging link: $ours set"
        env_fill "$file" "$theirs" "$secret" && log "messaging link: $theirs set"
        [[ "$(env_value "$messaging" "$ours")" == "$(env_value "$file" "$theirs")" ]] \
            || log "warning: $ours and $theirs differ: that link will refuse requests until they match"
    done
    env_fill "$messaging" MESSAGING_UNSUBSCRIBE__SECRET "$(new_secret)" && log "messaging link: MESSAGING_UNSUBSCRIBE__SECRET set"
    [[ -n "$(env_value "$messaging" MESSAGING_CONNECTORS__RESEND__API_KEY)" ]] \
        || log "note: no MESSAGING_CONNECTORS__RESEND__API_KEY in $messaging: email is off, inbox only"
    chmod 600 "$messaging" /etc/identity/env /etc/cms/env /etc/baldosa/env /etc/store/env
}

# --- releases -------------------------------------------------------------------------------------
point_current() { # root id
    ln -sfn "releases/$2" "$1/current.next"
    mv -T "$1/current.next" "$1/current"
}

restart_and_check() { # app
    local unit health
    unit="$(app_unit "$1")"
    [[ -n "$unit" ]] || return 0
    health="$(app_health "$1")"
    systemctl enable -q "$unit"
    systemctl restart "$unit"
    wait_http "$health"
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
    local app="${1:?usage: deploy.sh release <app> <id> <tarball>}" id="${2:?release id}" tarball="${3:?tarball}"
    [[ "$id" =~ ^[A-Za-z0-9._-]+$ ]] || die "odd release id '$id'"
    [[ -f "$tarball" ]] || die "no tarball at $tarball"
    local root bin dir previous
    root="$(app_root "$app")"
    bin="$(app_bin "$app")"
    dir="$root/releases/$id"

    install -d -m 755 "$root/releases"
    rm -rf "$dir.unpack"
    install -d -m 755 "$dir.unpack"
    tar -xzf "$tarball" -C "$dir.unpack" --no-same-owner
    if [[ -n "$bin" ]]; then
        [[ -f "$dir.unpack/$bin" ]] || die "$tarball has no $bin"
        chmod 755 "$dir.unpack/$bin"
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
    log "$app → $id"

    if ! restart_and_check "$app"; then
        log "$app $id failed its health check"
        journalctl -u "$(app_unit "$app")" -n 40 --no-pager >&2 || true
        if [[ -n "$previous" && "$previous" != "releases/$id" ]]; then
            point_current "$root" "${previous#releases/}"
            restart_and_check "$app" && log "rolled back to ${previous#releases/}"
        fi
        exit 1
    fi
    prune "$root"
}

rollback() {
    local app="${1:?usage: deploy.sh rollback <app>}" root previous current
    root="$(app_root "$app")"
    previous="$(cat "$root/.previous" 2>/dev/null || true)"
    [[ -n "$previous" && -d "$root/$previous" ]] || die "no previous release of $app"
    current="$(readlink "$root/current")"
    point_current "$root" "${previous#releases/}"
    printf '%s\n' "$current" >"$root/.previous"
    restart_and_check "$app" || die "$app is not healthy after the rollback"
    log "$app → ${previous#releases/}"
}

run() {
    local app="${1:?usage: deploy.sh run <identity|baldosa-api|finexito-api|cms-api|store-api|messaging-api> <args…>}" unit bin user envfile e
    shift
    unit="$(app_unit "$app")"; bin="$(app_bin "$app")"
    [[ -n "$unit" ]] || die "$app has no binary"
    user="$(systemctl show -P User "$unit")"
    envfile="/etc/$(basename "$(app_root "$app")")/env"
    local -a props=(-p "User=$user" -p "EnvironmentFile=-$envfile")
    # The unit's fixed settings; systemd prints them shell-quoted (root-owned unit files only).
    local -a envs=()
    eval "envs=($(systemctl show -P Environment "$unit"))"
    for e in "${envs[@]}"; do props+=(-E "$e"); done
    exec systemd-run --quiet --wait --pipe --collect "${props[@]}" "$(app_root "$app")/current/$bin" "$@"
}

smoke() {
    local path failed=0
    local -a paths=(/auth/readyz /baldosa/api/readyz /baldosa/ /finexito/api/healthz /finexito/ /c/api/healthz /c/ /admin/ /)
    # The store is checked once it has a release (deploys leave it out until vars.STORE_ENABLED).
    if [[ -e "$(app_root store-api)/current" ]]; then
        paths+=(/store/api/healthz /store/)
    fi
    # Messaging likewise (vars.MESSAGING_ENABLED).
    if [[ -e "$(app_root messaging-api)/current" ]]; then
        paths+=(/messaging/api/healthz)
    fi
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
    local app root
    for app in identity baldosa-api baldosa-web finexito-api finexito-web cms-api cms-web store-api store-web messaging-api admin-web landing; do
        root="$(app_root "$app")"
        printf '%-12s %s\n' "$app" "$(readlink "$root/current" 2>/dev/null || echo '(none)')"
    done
    systemctl --no-pager --plain list-units caddy.service cloudflared.service identity.service \
        baldosa-api.service finexito.service cms.service store.service messaging.service postgresql@17-main.service platform-backup.timer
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
