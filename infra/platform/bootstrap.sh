#!/usr/bin/env bash
# One-time move of the VM to the platform layout (docs/runbooks/platform.md). Run as root on the VM from
# a checkout of this repository (or the copy `just deploy-vm` leaves in /opt/baldosa/src):
#
#   sudo GOOGLE_CLIENT_ID=… GOOGLE_CLIENT_SECRET=… infra/platform/bootstrap.sh \
#       [--finexito-container NAME] [--finexito-port 3000]
#
# Idempotent. It:
#   1. sets up PostgreSQL 17 on the host with the identity, baldosa and finexito databases (+ _staging)
#      and the backup role (infra/postgres/setup-host.sh);
#   2. writes /opt/platform/.env and a new /opt/baldosa/.env (mode 600) when they do not exist yet:
#      generated secrets (signing key, service secret), the new database URLs, and the values that carry
#      over from the old /opt/baldosa/.env (tunnel token, R2 keys, admin emails), which is kept as
#      /opt/baldosa/.env.pre-platform;
#   3. stops the old Baldosa containers that the platform replaces (postgres, cloudflared, backup). Their
#      volumes are kept until you remove them (no data is needed: there are no real users yet);
#   4. starts the platform stack (creating the `platform` network) and attaches Finexito's app
#      container to it as `finexito`.
#
# Images: with --build (default when run from a checkout) it builds identity, API, web and backup images
# from this checkout on the VM (tag `bootstrap`, low priority); later deploys (`just deploy-vm` or a
# deploy from main) replace them. --no-build uses the images named in the .env files (GHCR).
# DNS is the last step and stays with you: the script prints it.
set -euo pipefail

finexito_container=""
finexito_port=3000
build=1
while [[ $# -gt 0 ]]; do
    case "$1" in
        --finexito-container) finexito_container="${2:?}"; shift 2 ;;
        --finexito-port) finexito_port="${2:?}"; shift 2 ;;
        --build) build=1; shift ;;
        --no-build) build=0; shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }

here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
creds=/root/platform-db-credentials
log() { printf 'bootstrap: %s\n' "$*" >&2; }

# --- 1. host PostgreSQL ---------------------------------------------------------------------------
"$repo/infra/postgres/setup-host.sh"

db_url() { grep -E "postgres://$1:" "$creds" 2>/dev/null | tail -n 1 | awk '{print $2}'; }
backup_password() { grep 'BACKUP_PGPASSWORD' "$creds" 2>/dev/null | tail -n 1 | awk '{print $NF}'; }
# The pre-platform copy first: `cat >/opt/baldosa/.env` below truncates that file before its heredoc reads
# the old values from it.
old_value() {
    local f
    for f in /opt/baldosa/.env.pre-platform /opt/baldosa/.env; do
        [[ -f "$f" ]] && { grep -E "^$1=" "$f" | tail -n 1 | cut -d= -f2- || true; return; }
    done
}

# --- 2. environment files -------------------------------------------------------------------------
install -d -m 755 /opt/platform /opt/platform/cloudflared /opt/baldosa
cp "$here/docker-compose.yml" "$here/Caddyfile" /opt/platform/
cp "$here/cloudflared/config.yml" /opt/platform/cloudflared/config.yml
cp "$repo/infra/docker-compose.yml" /opt/baldosa/docker-compose.yml

owner="${GHCR_OWNER:-ehsundar}"
service_secret=""
if [[ ! -f /opt/platform/.env ]]; then
    : "${GOOGLE_CLIENT_ID:?set GOOGLE_CLIENT_ID (Google Cloud console, web OAuth client)}"
    : "${GOOGLE_CLIENT_SECRET:?set GOOGLE_CLIENT_SECRET}"
    identity_url="$(db_url identity)"
    [[ -n "$identity_url" ]] || { log "no identity URL in $creds (role created earlier?): use setup-host.sh --rotate identity"; exit 1; }
    service_secret="$(openssl rand -hex 32)"
    signing_key="$(openssl genpkey -algorithm ed25519 -outform DER | base64 -w0)"
    umask 077
    cat >/opt/platform/.env <<ENV
# Written by infra/platform/bootstrap.sh on $(date -u +%F). Template: infra/platform/.env.example.
IDENTITY_IMAGE=${IDENTITY_IMAGE:-ghcr.io/$owner/identity}
BACKUP_IMAGE=${BACKUP_IMAGE:-ghcr.io/$owner/baldosa-backup}
PLATFORM_SITE=http://ehsandar.dev
PLATFORM_HOST=ehsandar.dev
FINEXITO_UPSTREAM=finexito:$finexito_port
CLOUDFLARE_TUNNEL_TOKEN=$(old_value CLOUDFLARE_TUNNEL_TOKEN)
IDENTITY_DATABASE_URL=$identity_url
IDENTITY_SERVER__PUBLIC_ORIGIN=https://ehsandar.dev
IDENTITY_GOOGLE__CLIENT_ID=$GOOGLE_CLIENT_ID
IDENTITY_GOOGLE__CLIENT_SECRET=$GOOGLE_CLIENT_SECRET
IDENTITY_SIGNING__PRIVATE_KEY=$signing_key
BALDOSA_SERVICE_SECRET=$service_secret
BACKUP_PGPASSWORD=$(backup_password)
BACKUP_DATABASES=identity baldosa finexito
R2_BACKUP_ENDPOINT=$(old_value R2_BACKUP_ENDPOINT)
R2_BACKUP_ACCESS_KEY_ID=$(old_value R2_BACKUP_ACCESS_KEY_ID)
R2_BACKUP_SECRET_ACCESS_KEY=$(old_value R2_BACKUP_SECRET_ACCESS_KEY)
R2_BACKUP_BUCKET=$(old_value R2_BACKUP_BUCKET)
ENV
    log "wrote /opt/platform/.env"
fi

if [[ ! -f /opt/baldosa/.env.pre-platform ]]; then
    [[ -f /opt/baldosa/.env ]] && cp -p /opt/baldosa/.env /opt/baldosa/.env.pre-platform
    [[ -n "$service_secret" ]] || service_secret="$(grep -E '^BALDOSA_SERVICE_SECRET=' /opt/platform/.env | cut -d= -f2-)"
    baldosa_url="$(db_url baldosa)"
    [[ -n "$baldosa_url" ]] || { log "no baldosa URL in $creds: use setup-host.sh --rotate baldosa"; exit 1; }
    umask 077
    cat >/opt/baldosa/.env <<ENV
# Written by infra/platform/bootstrap.sh on $(date -u +%F). Template: infra/.env.production.example.
API_IMAGE=ghcr.io/$owner/baldosa-api
WEB_IMAGE=ghcr.io/$owner/baldosa-web
BALDOSA_DATABASE_URL=$baldosa_url
BALDOSA_SERVER__CORS_ORIGINS=["https://ehsandar.dev"]
BALDOSA_PUBLIC__CDN_BASE_URL=$(old_value BALDOSA_PUBLIC__CDN_BASE_URL || true)
BALDOSA_PUBLIC__WEB_BASE_URL=https://ehsandar.dev/baldosa
BALDOSA_STORAGE__ENDPOINT=$(old_value BALDOSA_STORAGE__ENDPOINT)
BALDOSA_STORAGE__ACCESS_KEY_ID=$(old_value BALDOSA_STORAGE__ACCESS_KEY_ID)
BALDOSA_STORAGE__SECRET_ACCESS_KEY=$(old_value BALDOSA_STORAGE__SECRET_ACCESS_KEY)
BALDOSA_STORAGE__PUBLIC_BUCKET=$(old_value BALDOSA_STORAGE__PUBLIC_BUCKET)
BALDOSA_STORAGE__PRIVATE_BUCKET=$(old_value BALDOSA_STORAGE__PRIVATE_BUCKET)
BALDOSA_AUTH__SERVICE_SECRET=$service_secret
BALDOSA_AUTH__ADMIN_EMAILS=$(old_value BALDOSA_AUTH__ADMIN_EMAILS)
ENV
    log "wrote /opt/baldosa/.env (the old one is /opt/baldosa/.env.pre-platform)"
fi
deploy_user="$(stat -c %U /opt/baldosa)"
chown -R "$deploy_user": /opt/platform /opt/baldosa/.env /opt/baldosa/docker-compose.yml

# --- 3. retire what the platform replaces ---------------------------------------------------------
for c in $(docker ps -aq --filter label=com.docker.compose.project=baldosa-production); do
    svc="$(docker inspect -f '{{ index .Config.Labels "com.docker.compose.service" }}' "$c")"
    case "$svc" in
        postgres|cloudflared|backup) log "stopping old $svc"; docker rm -f "$c" >/dev/null ;;
    esac
done

# --- 4. images and the platform stack -------------------------------------------------------------
if [[ "$build" == "1" ]]; then
    log "building images from $repo (this takes a while on a small VM)"
    nice -n 15 docker build -t identity:bootstrap "$repo/identity"
    nice -n 15 docker build -t baldosa-backup:bootstrap "$repo/infra/backup"
    nice -n 15 docker build -f "$repo/server/Dockerfile" -t baldosa-api:bootstrap "$repo"
    nice -n 15 docker build -f "$repo/infra/web/Dockerfile" -t baldosa-web:bootstrap "$repo"
    export IDENTITY_IMAGE=identity BACKUP_IMAGE=baldosa-backup API_IMAGE=baldosa-api WEB_IMAGE=baldosa-web
    export IDENTITY_TAG=bootstrap BACKUP_TAG=bootstrap API_TAG=bootstrap WEB_TAG=bootstrap
fi
(cd /opt/platform && docker compose up -d --remove-orphans)
if [[ -n "$finexito_container" ]]; then
    if docker inspect -f '{{ json .NetworkSettings.Networks }}' "$finexito_container" | grep -q '"platform"'; then
        log "$finexito_container is already on the platform network"
    else
        docker network connect --alias finexito platform "$finexito_container"
        log "attached $finexito_container to the platform network as finexito:$finexito_port"
    fi
else
    log "WARNING: no --finexito-container: / will answer 502 until Finexito joins the platform network"
fi
(cd /opt/baldosa && docker compose up -d --remove-orphans)

log "checking the gateway from inside the platform network"
for path in /auth/readyz /baldosa/api/readyz /baldosa/; do
    code="$(docker run --rm --network platform curlimages/curl:8.11.1 -s -o /dev/null -w '%{http_code}' \
        -H 'Host: ehsandar.dev' "http://caddy:80$path" || true)"
    log "  $path → $code"
done

cat >&2 <<'NEXT'

Next (you):
  1. Google Cloud console → the web OAuth client → Authorised redirect URIs:
       https://ehsandar.dev/auth/google/callback
  2. Cloudflare DNS for ehsandar.dev: replace the apex A/AAAA records with a proxied CNAME
       ehsandar.dev → eb1763a1-303d-42ad-aa6e-e321810a5d33.cfargotunnel.com
     (or: cloudflared tunnel route dns -f baldosa-hetzner ehsandar.dev). Finexito keeps working: the
     gateway forwards / to it.
  3. Once https://ehsandar.dev/ and https://ehsandar.dev/baldosa/ work, stop Finexito's own Caddy.
  4. Point Finexito at the host database (postgres://finexito:…@172.30.0.1:5432/finexito, in
     /root/platform-db-credentials) and remove its Postgres container.
NEXT
