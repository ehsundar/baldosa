#!/usr/bin/env bash
# Deploys what a release has built to the VM over SSH, then checks the public addresses. The last step of a release,
# the same on GitHub (.github/workflows/deploy.yml) and from the laptop (platform/release.sh).
#
#   platform/ship.sh <host> <id> <folder>
#
#   host      an SSH host that logs in as root on the VM
#   id        the release's id: the commit's sha
#   folder    baldosa.tar.gz, <web>.tar.gz for every web app, mosaic-apps.tar.gz and, if the firmware is new, mosaic.bin
#
#   FIRMWARE_NOTES=text   what is new in the firmware
#   PLATFORM_URL          the public origin to check afterwards (default https://baldosa.app)
set -euo pipefail

host="${1:?usage: ship.sh <host> <id> <folder>}"
id="${2:?usage: ship.sh <host> <id> <folder>}"
folder="$(cd "${3:?usage: ship.sh <host> <id> <folder>}" && pwd)"
platform_url="${PLATFORM_URL:-https://baldosa.app}"
cdn_url=https://cdn.baldosa.app
# landing first: the other web apps link to its pages and icons.
webs="landing tiles-web todos-web cms-web store-web admin-web mosaic-web scribe-web"

export COPYFILE_DISABLE=1 # macOS tar: no AppleDouble files or xattrs in the tarballs

log() { printf 'ship: %s\n' "$*" >&2; }
die() { log "error: $*"; exit 1; }

[[ "$id" =~ ^[0-9a-f]{40}$ ]] || die "the id is a commit's full sha, not '$id'"
cd "$(dirname "$0")/.."

work="$(mktemp -d)"; trap 'rm -rf "$work"' EXIT
mkdir "$work/releases"
tar --no-xattrs -czf "$work/releases/landing.tar.gz" -C landing --exclude README.md .
for name in baldosa $webs; do
    [[ "$name" == landing ]] || cp "$folder/$name.tar.gz" "$work/releases/" || die "$name was not built"
done
cp "$folder/mosaic-apps.tar.gz" "$work/releases/" || die "mosaic's apps were not packed"
# Offered to devices last, when everything they talk to is live. --if-newer: the version may have been withdrawn since
firmware=:
if [[ -f "$folder/mosaic.bin" ]]; then
    cp "$folder/mosaic.bin" "$work/releases/"
    firmware="\$d run mosaic firmware publish \$r/mosaic.bin --if-newer --notes $(printf %q "${FIRMWARE_NOTES:-}")"
fi
tar --no-xattrs -czf "$work/bundle.tar.gz" platform landing -C "$work" releases

log "$id → $host"
scp -q "$work/bundle.tar.gz" "$host:/tmp/deploy-$id.tar.gz"
# shellcheck disable=SC2087 # expanded here on purpose: the id, the web apps and the firmware
ssh "$host" bash -s <<REMOTE
set -euo pipefail
b=/tmp/deploy-$id.tar.gz; trap 'rm -f \$b' EXIT
rm -rf /opt/platform/src.next && mkdir -p /opt/platform/src.next
tar -xzf \$b -C /opt/platform/src.next --no-same-owner
rm -rf /opt/platform/src && mv /opt/platform/src.next /opt/platform/src
d=/opt/platform/src/platform/deploy.sh; r=/opt/platform/src/releases
\$d config /opt/platform/src --releases-follow
\$d release baldosa $id \$r/baldosa.tar.gz
# Plans and products from the repository (store/catalogue.json, compiled in)
\$d run store catalogue apply
for web in $webs; do \$d release \$web $id \$r/\$web.tar.gz; done
\$d smoke
$firmware
# Only uploaded: an admin publishes them (mosaic/docs/apps.md §8)
tar -xzf \$r/mosaic-apps.tar.gz -C \$r --no-same-owner
\$d run mosaic upload \$r/mosaic-apps --if-new --source $id
rm -rf \$r
REMOTE

log "public check"
# The sites and the apps production has always served; `deploy.sh smoke` above checked every served app.
paths="/auth/readyz /tiles/api/readyz /tiles/ /todos/api/healthz /todos/ /c/api/healthz /c/ /admin/ /bus/api/healthz /store/api/healthz /store/ /mosaic/api/healthz /mosaic/ /scribe/ /stats/api/healthz / /apps/ /sw.js"
for p in $paths; do
    type="$(curl -fsS -o /dev/null -w '%{content_type}' "$platform_url$p")" || die "$platform_url$p failed"
    [[ "$p" != */api/* || "$type" != text/html* ]] || die "$platform_url$p answers with a web page, not the API"
done
# Browsers only read the wall from the bucket if its CORS rules allow the site's origin
# (platform/r2/buckets.json); curl alone would not notice.
curl -fsSI -H "Origin: $platform_url" "$cdn_url/tiles/world.json?cors-check=$id" \
    | grep -qi "^access-control-allow-origin: $platform_url" \
    || die "$cdn_url does not allow the origin $platform_url (CORS): run just r2-apply"
log "released $id"
