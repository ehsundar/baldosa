#!/usr/bin/env bash
# Host setup for the VM (ADR-0019, platform/docs/runbooks/platform.md). Idempotent; run as root from a checkout
# (or the copy the deploy leaves in /opt/platform/src):
#
#   sudo platform/setup.sh
#
# It installs Caddy, cloudflared, rclone and PostgreSQL 17 (platform/postgres/setup-host.sh, with the peer
# map that lets the one process log in as each app's role), creates the system users `baldosa` (the one
# process, baldosa.service, ADR-0040) and `cloudflared` (`backup` already exists), the release and web
# directories, the secret files of cloudflared and the backup from the templates in platform/env/ (never
# overwriting real ones; /etc/baldosa/secrets.toml is made empty by deploy.sh config: fill it in from
# platform/config/secrets.example.toml), closes HTTP(S) in ufw (Cloudflare Tunnel is the only way in), and
# finally runs `platform/deploy.sh config` to install the gateway, tunnel, units and configuration. Releases (binaries, web builds)
# arrive with the deploy workflow.
set -euo pipefail

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/.." && pwd)"
log() { printf 'setup: %s\n' "$*" >&2; }

# --- packages -------------------------------------------------------------------------------------
export DEBIAN_FRONTEND=noninteractive
if [[ ! -f /etc/apt/sources.list.d/caddy-stable.list ]]; then
    log "adding the Caddy apt repository"
    curl -1sLf https://dl.cloudsmith.io/public/caddy/stable/gpg.key \
        | gpg --dearmor --yes -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
    curl -1sLf https://dl.cloudsmith.io/public/caddy/stable/debian.deb.txt \
        >/etc/apt/sources.list.d/caddy-stable.list
fi
if [[ ! -f /etc/apt/sources.list.d/cloudflared.list ]]; then
    log "adding the cloudflared apt repository"
    curl -fsSL https://pkg.cloudflare.com/cloudflare-main.gpg -o /usr/share/keyrings/cloudflare-main.gpg
    echo 'deb [signed-by=/usr/share/keyrings/cloudflare-main.gpg] https://pkg.cloudflare.com/cloudflared any main' \
        >/etc/apt/sources.list.d/cloudflared.list
fi
apt-get update -q
apt-get install -y -q caddy cloudflared rclone curl ca-certificates

"$here/postgres/setup-host.sh"

# --- users and directories ------------------------------------------------------------------------
for user in baldosa cloudflared; do
    if ! id "$user" >/dev/null 2>&1; then
        useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$user"
        log "created system user $user"
    fi
done

install -d -m 755 /opt/baldosa/releases /opt/platform
touch /opt/baldosa/.one-binary
install -d -m 755 /srv/www /srv/www/tiles/releases /srv/www/todos/releases /srv/www/cms/releases /srv/www/store/releases /srv/www/admin/releases /srv/www/mosaic/releases /srv/www/scribe/releases /srv/www/landing/releases

secret_file() { # template destination
    local template="$1" dest="$2"
    install -d -m 755 "$(dirname "$dest")"
    if [[ ! -f "$dest" ]]; then
        install -m 600 "$template" "$dest"
        log "WROTE A TEMPLATE to $dest: fill in the real values"
    fi
    chmod 600 "$dest"
}
secret_file "$here/env/cloudflared.env.example" /etc/cloudflared/env
secret_file "$here/env/backup.env.example" /etc/platform/backup.env

# --- firewall: no public HTTP(S); the tunnel dials out --------------------------------------------
if command -v ufw >/dev/null 2>&1 && ufw status | grep -q "Status: active"; then
    for rule in 80/tcp 443/tcp 443/udp; do
        while ufw status | grep -qE "^$rule +ALLOW"; do ufw --force delete allow "$rule" >/dev/null; done
    done
    log "ufw: 80/443 closed"
fi

# `platform …` anywhere on the VM = platform/deploy.sh of the deployed checkout (/opt/platform/src).
ln -sfn /opt/platform/src/platform/deploy.sh /usr/local/sbin/platform

"$here/deploy.sh" config "$repo"
log "done. Next: releases via the deploy workflow (or platform/deploy.sh release …)"
