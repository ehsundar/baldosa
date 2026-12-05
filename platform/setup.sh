#!/usr/bin/env bash
# Host setup for the VM (ADR-0019, docs/runbooks/platform.md). Idempotent; run as root from a checkout
# (or the copy the deploy leaves in /opt/platform/src):
#
#   sudo platform/setup.sh
#
# It installs Caddy, cloudflared, rclone and PostgreSQL 17 (platform/postgres/setup-host.sh), creates a
# system user per native service (identity, baldosa, cloudflared; `backup` already exists), the release
# and web directories, empty secret files from the templates in platform/env/ (never overwriting real
# ones), closes HTTP(S) in ufw (Cloudflare Tunnel is the only way in), and finally runs
# `platform/deploy.sh config` to install the gateway, tunnel and units. Releases (binaries, web builds)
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
for user in identity baldosa cloudflared; do
    if ! id "$user" >/dev/null 2>&1; then
        useradd --system --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$user"
        log "created system user $user"
    fi
done

install -d -m 755 /opt/identity/releases /opt/baldosa/releases /opt/platform /opt/finexito
install -d -m 755 /srv/www /srv/www/baldosa/releases /srv/www/landing/releases
# Finexito's uploads: written by the container user (uid 1000, gid 999), read by Caddy.
install -d -m 755 -o 1000 -g 999 /srv/finexito/storage /srv/finexito/storage/public /srv/finexito/storage/private

secret_file() { # template destination
    local template="$1" dest="$2"
    install -d -m 755 "$(dirname "$dest")"
    if [[ ! -f "$dest" ]]; then
        install -m 600 "$template" "$dest"
        log "WROTE A TEMPLATE to $dest: fill in the real values"
    fi
    chmod 600 "$dest"
}
secret_file "$here/env/identity.env.example" /etc/identity/env
secret_file "$here/env/baldosa.env.example" /etc/baldosa/env
secret_file "$here/env/cloudflared.env.example" /etc/cloudflared/env
secret_file "$here/env/backup.env.example" /etc/platform/backup.env
secret_file "$repo/finexito/.env.example" /opt/finexito/.env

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
